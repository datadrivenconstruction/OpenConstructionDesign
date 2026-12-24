// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The walls of a level by place, for the plan of a pulled wall end: read once per model state,
//! so the moves of one drag look only at the walls around those that change.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use crate::{Error, Model};

type P = (f64, f64);
/// Id and axis.
pub(crate) type Axis = (i64, P, P);

/// Side of a grid cell, metres.
const CELL: f64 = 4.0;
/// A box over more cells than this is compared with every wall instead.
const MANY: f64 = 1024.0;
/// Joined ends lie this near to an axis at most (`modify::JOIN_TOL`), with a margin.
const GAP: f64 = 1e-3;

/// The last level read: writes counted on the connection then, and the level.
#[derive(Default)]
pub(crate) struct Kept(Mutex<Option<(u64, i64, Arc<LevelWalls>)>>);

pub(crate) struct LevelWalls {
    /// By id: id, ends, bulge.
    walls: Vec<(i64, P, P, f64)>,
    cells: HashMap<(i64, i64), Vec<usize>>,
    /// Walls over too many cells.
    long: Vec<usize>,
}

/// Cells of the box around `a`-`b`; None when there are too many.
fn cells(a: P, b: P) -> Option<impl Iterator<Item = (i64, i64)>> {
    let lo = |p: f64, q: f64| ((p.min(q) - GAP) / CELL).floor();
    let hi = |p: f64, q: f64| ((p.max(q) + GAP) / CELL).floor();
    let (x0, x1, y0, y1) = (lo(a.0, b.0), hi(a.0, b.0), lo(a.1, b.1), hi(a.1, b.1));
    ((x1 - x0 + 1.0) * (y1 - y0 + 1.0) <= MANY)
        .then(|| (x0 as i64..=x1 as i64).flat_map(move |x| (y0 as i64..=y1 as i64).map(move |y| (x, y))))
}

fn boxes_meet(a: P, b: P, c: P, d: P) -> bool {
    let apart = |p: f64, q: f64, r: f64, s: f64| p.max(q) + GAP < r.min(s) || r.max(s) + GAP < p.min(q);
    !apart(a.0, b.0, c.0, d.0) && !apart(a.1, b.1, c.1, d.1)
}

impl LevelWalls {
    fn read(db: &Connection, level: i64) -> Result<Self, Error> {
        let walls: Vec<(i64, P, P, f64)> = db
            .prepare_cached("SELECT id,ax,ay,bx,by,bulge FROM wall WHERE level=?1 ORDER BY id")?
            .query_map([level], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?), r.get(5)?)))?
            .collect::<Result<_, _>>()?;
        let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        let mut long = vec![];
        for (i, w) in walls.iter().enumerate() {
            match cells(w.1, w.2) {
                Some(cs) => cs.for_each(|c| grid.entry(c).or_default().push(i)),
                None => long.push(i),
            }
        }
        Ok(LevelWalls { walls, cells: grid, long })
    }

    fn near(&self, a: P, b: P) -> Vec<&(i64, P, P, f64)> {
        let meets = |w: &&(i64, P, P, f64)| boxes_meet(a, b, w.1, w.2);
        match cells(a, b) {
            Some(cs) => {
                let mut at: BTreeSet<usize> = self.long.iter().copied().collect();
                for c in cs {
                    at.extend(self.cells.get(&c).into_iter().flatten());
                }
                at.into_iter().map(|i| &self.walls[i]).filter(meets).collect()
            }
            None => self.walls.iter().filter(meets).collect(),
        }
    }
}

/// The level around the pulled wall `own`, as it was before the pull.
pub(crate) struct Around {
    level: Arc<LevelWalls>,
    own: i64,
}

fn is_straight(w: &(i64, P, P, f64)) -> bool {
    w.3.abs() < 1e-9 && (w.2 .0 - w.1 .0).hypot(w.2 .1 - w.1 .1) > 1e-9
}

impl Around {
    /// Straight walls near the segment `a`-`b`, the pulled one too, by id.
    pub(crate) fn all(&self, a: P, b: P) -> Vec<Axis> {
        self.level.near(a, b).into_iter().filter(|w| is_straight(w)).map(|w| (w.0, w.1, w.2)).collect()
    }

    /// The same without the pulled wall.
    pub(crate) fn others(&self, a: P, b: P) -> Vec<Axis> {
        let mut out = self.all(a, b);
        out.retain(|w| w.0 != self.own);
        out
    }

    /// Curved walls near the segment, without the pulled one.
    pub(crate) fn arcs(&self, a: P, b: P) -> Vec<Axis> {
        let near = self.level.near(a, b).into_iter();
        near.filter(|w| w.3.abs() >= 1e-9 && w.0 != self.own).map(|w| (w.0, w.1, w.2)).collect()
    }

    /// The straight wall `id` before the pull.
    pub(crate) fn wall(&self, id: i64) -> Option<Axis> {
        let i = self.level.walls.binary_search_by_key(&id, |w| w.0).ok()?;
        let w = &self.level.walls[i];
        is_straight(w).then_some((w.0, w.1, w.2))
    }

    /// Straight walls near the segment with the planned axes `axes` in place; every wall of the
    /// plan is among them.
    pub(crate) fn planned(&self, axes: &[Axis], a: P, b: P) -> Vec<Axis> {
        let mut out = self.all(a, b);
        out.retain(|w| !axes.iter().any(|x| x.0 == w.0));
        out.extend(axes.iter().filter(|x| self.wall(x.0).is_some()));
        out
    }
}

impl Model {
    /// The walls around wall `own` on its level. Kept until the next write on this connection; not
    /// kept inside a transaction, which may still be rolled back.
    pub(crate) fn walls_around(&self, own: i64) -> Result<Around, Error> {
        let level: i64 = self.db.query_row("SELECT level FROM wall WHERE id=?1", [own], |r| r.get(0))?;
        if !self.db.is_autocommit() {
            return Ok(Around { level: Arc::new(LevelWalls::read(&self.db, level)?), own });
        }
        let writes = self.db.total_changes();
        let mut kept = self.level_walls.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((w, l, walls)) = &*kept {
            if *w == writes && *l == level {
                return Ok(Around { level: walls.clone(), own });
            }
        }
        let walls = Arc::new(LevelWalls::read(&self.db, level)?);
        *kept = Some((writes, level, walls.clone()));
        Ok(Around { level: walls, own })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerSpec, WallSpec};

    /// The walls found by place are those whose box is near, on a level with one very long wall.
    #[test]
    fn near_walls_are_those_a_look_at_every_wall_finds() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let layer = [LayerSpec { material: "c".into(), thickness: 0.2 }];
        let wall_type = m.add_wall_type("W", &layer).unwrap();
        let mut seed = 7u64;
        let mut of = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) % n) as f64
        };
        let mut axes = vec![((-9000.0, -9000.0), (9000.0, 9000.0))];
        for _ in 0..400 {
            let a = (of(60) - 30.0, of(60) - 30.0);
            axes.push((a, (a.0 + of(12) + 1.0, a.1 + of(12) - 6.0)));
        }
        for &(a, b) in &axes {
            m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
        }
        let walls = LevelWalls::read(&m.db, level).unwrap();
        assert_eq!(walls.long.len(), 1);
        let mut found = 0;
        for _ in 0..200 {
            let a = (of(80) - 40.0, of(80) - 40.0);
            let b = (a.0 + of(9), a.1 - of(9));
            let near: Vec<i64> = walls.near(a, b).iter().map(|w| w.0).collect();
            let all: Vec<i64> = walls.walls.iter().filter(|w| boxes_meet(a, b, w.1, w.2)).map(|w| w.0).collect();
            assert_eq!(near, all, "{a:?} {b:?}");
            found += near.len();
        }
        assert!(found > 400, "{found}");
    }
}
