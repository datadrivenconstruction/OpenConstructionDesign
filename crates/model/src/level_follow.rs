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
                let sql = "SELECT id, base_offset+height FROM curtain_wall WHERE level=?1 AND abs(base_offset+height-?2)<?3 \
                           AND top_profile IS NULL ORDER BY id";
                let mut st = self.db.prepare(sql)?;
                for row in st.query_map(params![level, old, SAME], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))? {
                    let (id, h) = row?;
                    out.push(("curtain_wall", id, h, new));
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
                ("curtain_wall", "SELECT id, base_offset+height FROM curtain_wall WHERE level=?1 AND base_offset+height>?2 AND top_profile IS NULL ORDER BY id"),
                ("ceiling", "SELECT id, height FROM ceiling WHERE level=?1 AND height>?2 ORDER BY id"),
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
            if self.stair_layout(stair).is_err() || self.stair_well_edited(stair)? {
                out.push(("stair", stair, rise, storey(&after, a).unwrap_or(rise)));
            }
        }
        out.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        out.dedup_by_key(|x| (x.0, x.1));
        Ok(out)
    }
}

impl Model {
    /// A new empty storey as high as the one of `below`, put on top of it: that level and all
    /// above move up with what stands on them, and what ended there now ends at the new level.
    /// One undo step. The new level.
    pub fn insert_storey(&mut self, below: i64, name: &str) -> Result<i64, Error> {
        let levels = self.level_list()?;
        let none = || Error::Invalid("no level above to move".into());
        let base = levels.iter().find(|l| l.0 == below).ok_or_else(none)?.2;
        let next = levels.iter().map(|l| l.2).filter(|z| *z > base + SAME).reduce(f64::min).ok_or_else(none)?;
        let round = |z: f64| (z / crate::LEVEL_STEP).round() * crate::LEVEL_STEP;
        let moved: Vec<(i64, String, f64)> = levels
            .iter()
            .filter(|l| l.2 > next - SAME)
            .map(|l| (l.0, l.1.clone(), round(l.2 + next - base)))
            .collect();
        let displaced: Vec<i64> = levels.iter().filter(|l| (l.2 - next).abs() < SAME).map(|l| l.0).collect();
        self.atomic("level_insert", |m| {
            let new = m.add_level(name, next)?;
            // before the move, while both levels stand at one height and nothing changes shape
            m.op("level_retarget", |db| {
                let mut inv = Inv::default();
                let h = round(next - base);
                inv = crate::constraints::retarget_storey(db, inv, &displaced, new, next - SAME, h)?;
                for table in ["col", "beam", "shaft", "ramp", "stair"] {
                    let sql = format!(
                        "SELECT e.id FROM {table} e JOIN level l ON l.id=e.level WHERE e.top_level=?1 AND l.elevation<?2"
                    );
                    for &old in &displaced {
                        let mut st = db.prepare(&sql)?;
                        let ids: Vec<i64> = st.query_map(params![old, next - SAME], |r| r.get(0))?.collect::<Result<_, _>>()?;
                        for id in ids {
                            inv = inv.restore(db, table, "id", id)?;
                            db.execute(&format!("UPDATE {table} SET top_level=?2 WHERE id=?1"), params![id, new])?;
                        }
                    }
                }
                Ok(((), new, inv))
            })?;
            m.update_levels(&moved)?;
            Ok(new)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        ConstraintKind, ConstraintSpec, LayerSpec, MeasureAnchor as Anchor, MeasureKind, MeasureSpec, Model, ShaftSpec,
        ViewKey,
        WallSpec,
    };

    fn storeys() -> (Model, [i64; 3]) {
        let mut m = Model::open(":memory:").unwrap();
        let l = [("A", 100.0), ("B", 103.0), ("C", 106.0)].map(|(n, z)| m.add_level(n, z).unwrap());
        (m, l)
    }

    fn gap(a: i64, b: i64) -> ConstraintSpec {
        ConstraintSpec { kind: ConstraintKind::LevelGap, walls: vec![a, b], value: None }
    }

    #[test]
    fn a_wall_tied_to_the_level_above_ends_at_the_inserted_one() {
        let (mut m, [low, mid, _]) = storeys();
        let layer = LayerSpec { material: "c".into(), thickness: 0.2 };
        let t = m.add_wall_type("W", &[layer]).unwrap();
        let (a, b) = ((0.0, 0.0), (4.0, 0.0));
        let wall = WallSpec { a, b, level: low, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        let w = m.add_walls_bound(&[wall], &[0.0]).unwrap()[0];
        let state = |m: &Model| -> (f64, Vec<i64>) {
            let h = m.sql().query_row("SELECT height FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
            let rules = m.constraints().unwrap();
            let top = rules.iter().filter(|(_, s)| s.kind == ConstraintKind::TopToLevel).map(|(_, s)| s.walls[1]);
            (h, top.collect())
        };
        assert_eq!(state(&m), (3.0, vec![mid]), "bound when added");
        let new = m.insert_storey(low, "New").unwrap();
        assert_eq!(state(&m), (3.0, vec![new]));
        m.undo().unwrap();
        assert_eq!(state(&m), (3.0, vec![mid]));
    }

    #[test]
    fn gap_rules_keep_the_levels_below_where_they_are() {
        let (mut m, [low, mid, top]) = storeys();
        m.add_constraint(&gap(low, mid)).unwrap();
        m.add_constraint(&gap(top, low)).unwrap();
        let rules = |m: &Model| -> Vec<(Vec<i64>, Option<f64>)> {
            m.constraints().unwrap().into_iter().map(|(_, s)| (s.walls, s.value)).collect()
        };
        let (before, z) = (rules(&m), m.level_elevations().unwrap());
        let new = m.insert_storey(low, "New").unwrap();
        let after = m.level_elevations().unwrap();
        assert_eq!((after[&low], after[&new], after[&mid], after[&top]), (100.0, 103.0, 106.0, 109.0));
        assert_eq!(rules(&m), vec![(vec![low, new], Some(3.0)), (vec![top, low], Some(-9.0))]);
        m.undo().unwrap();
        assert_eq!((rules(&m), m.level_elevations().unwrap()), (before, z));
    }

    #[test]
    fn a_driving_level_measurement_moves_to_the_inserted_level() {
        let (mut m, [low, mid, _]) = storeys();
        let spec = MeasureSpec {
            kind: MeasureKind::Distance,
            view: ViewKey::ThreeD,
            pins: m.measure_pins(&[Anchor::Level { id: low }, Anchor::Level { id: mid }]).unwrap(),
            label: String::new(),
        };
        let id = m.add_measure(&spec).unwrap();
        m.set_measure_driving(id, true).unwrap();
        let held = |m: &Model| -> Vec<i64> {
            let rules = m.constraints().unwrap();
            rules.into_iter().flat_map(|(_, s)| s.walls).collect()
        };
        let new = m.insert_storey(low, "New").unwrap();
        assert_eq!((held(&m), m.level_elevations().unwrap()[&low]), (vec![low, new], 100.0));
        m.undo().unwrap();
        assert_eq!(held(&m), vec![low, mid]);
    }

    #[test]
    fn a_storey_put_between_two_takes_what_ended_there_and_raises_the_rest() {
        let mut m = Model::open(":memory:").unwrap();
        let [low, mid, top] = [("A", 100.0), ("B", 103.0), ("C", 106.0)].map(|(n, z)| m.add_level(n, z).unwrap());
        let ring = vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        let shaft = |level, top_level| ShaftSpec { level, top_level, base_offset: 0.0, top_offset: 0.0, ring: ring.clone() };
        let short = m.add_shaft(&shaft(low, mid)).unwrap();
        let through = m.add_shaft(&shaft(low, top)).unwrap();
        let before = m.level_elevations().unwrap();
        let new = m.insert_storey(low, "New").unwrap();
        let after = m.level_elevations().unwrap();
        assert_eq!((after[&new], after[&mid], after[&top]), (103.0, 106.0, 109.0));
        let ends = |m: &Model, id: i64| -> i64 {
            m.sql().query_row("SELECT top_level FROM shaft WHERE id=?1", [id], |r| r.get(0)).unwrap()
        };
        assert_eq!((ends(&m, short), ends(&m, through)), (new, top));
        m.undo().unwrap();
        assert_eq!(m.level_elevations().unwrap(), before);
        assert_eq!((ends(&m, short), ends(&m, through)), (mid, top));
    }
}
