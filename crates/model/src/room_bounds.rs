// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What bounds a room: the walls and separators whose faces carry the outline edges. One index
//! per level (walls and separators read once, bucketed in a grid), so the boundaries of every room
//! of a level cost the edges of the rooms, not edges times walls.

use crate::rooms::{Boundary, SepSpec};
use crate::{Error, Model};
use ddc_geom::{v2, V2};
use std::collections::{BTreeMap, HashMap};

const EPS: f64 = 1e-6;
/// An object spanning more cells than this is checked for every edge instead of bucketed.
const MAX_CELLS: i64 = 4096;

type Wall = (i64, V2, V2, f64, f64);

/// Walls (axis, lower and upper face along the left normal) and separators of one level.
pub(crate) struct BoundaryIndex {
    walls: Vec<Wall>,
    seps: Vec<(i64, V2, V2)>,
    cell: f64,
    /// Object boxes (walls first, then separators) -> grid cell -> object numbers.
    grid: HashMap<(i64, i64), Vec<u32>>,
    /// Too large or not finite: always candidates.
    always: Vec<u32>,
}

impl BoundaryIndex {
    fn new(walls: Vec<Wall>, seps: Vec<(i64, SepSpec)>) -> Self {
        let seps: Vec<(i64, V2, V2)> = seps
            .into_iter()
            .map(|(id, s)| (id, v2(s.a.0, s.a.1), v2(s.b.0, s.b.1)))
            .collect();
        // box of an object: the axis grown by how far its faces can lie from it
        let boxes: Vec<[f64; 4]> = walls
            .iter()
            .map(|&(_, a, b, lo, hi)| grow(a, b, lo.abs().max(hi.abs()) + EPS))
            .chain(seps.iter().map(|&(_, a, b)| grow(a, b, EPS)))
            .collect();
        let finite: Vec<&[f64; 4]> = boxes.iter().filter(|b| b.iter().all(|v| v.is_finite())).collect();
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for b in &finite {
            x0 = x0.min(b[0]);
            y0 = y0.min(b[1]);
            x1 = x1.max(b[2]);
            y1 = y1.max(b[3]);
        }
        let n = finite.len().max(1) as f64;
        let area = ((x1 - x0) * (y1 - y0)).max(1.0);
        let cell = if finite.is_empty() { 1.0 } else { ((area / n).sqrt() * 2.0).max(0.5) };
        let mut grid: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        let mut always = vec![];
        for (k, b) in boxes.iter().enumerate() {
            match cells(b, cell) {
                Some(((cx0, cy0), (cx1, cy1))) if (cx1 - cx0 + 1) * (cy1 - cy0 + 1) <= MAX_CELLS => {
                    for cx in cx0..=cx1 {
                        for cy in cy0..=cy1 {
                            grid.entry((cx, cy)).or_default().push(k as u32);
                        }
                    }
                }
                _ => always.push(k as u32),
            }
        }
        Self { walls, seps, cell, grid, always }
    }

    /// Candidate objects for a box, ascending and once each.
    fn near(&self, b: [f64; 4]) -> Vec<u32> {
        let mut out = self.always.clone();
        match cells(&b, self.cell) {
            Some(((cx0, cy0), (cx1, cy1))) if (cx1 - cx0 + 1) * (cy1 - cy0 + 1) <= MAX_CELLS => {
                for cx in cx0..=cx1 {
                    for cy in cy0..=cy1 {
                        if let Some(v) = self.grid.get(&(cx, cy)) {
                            out.extend_from_slice(v);
                        }
                    }
                }
            }
            _ => out.extend(0..(self.walls.len() + self.seps.len()) as u32),
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Boundaries of a room with these rings, ascending.
    pub(crate) fn of(&self, rings: &[Vec<(f64, f64)>]) -> Vec<Boundary> {
        let nw = self.walls.len() as u32;
        let mut out: Vec<Boundary> = vec![];
        for ring in rings {
            for i in 0..ring.len() {
                let (p, e) = (ring[i], ring[(i + 1) % ring.len()]);
                let (p, e) = (v2(p.0, p.1), v2(e.0, e.1));
                let d = e - p;
                let dl = d.len();
                if dl <= 0.0 {
                    continue;
                }
                // Overlap of the edge with the object's span along the edge axis (not just the midpoint):
                // collinear walls merge into one long outline edge.
                let ed = v2(d.x / dl, d.y / dl);
                let span = |a: V2, b: V2| -> (f64, f64) {
                    let (s0, s1) = ((a - p).dot(ed), (b - p).dot(ed));
                    (s0.min(s1).max(0.0), s0.max(s1).min(dl))
                };
                let near = self.near(grow(p, e, EPS));
                let mut wall_iv: Vec<(f64, f64)> = vec![];
                for &k in near.iter().take_while(|k| **k < nw) {
                    let (wid, a, b, lo, hi) = self.walls[k as usize];
                    let u = b - a;
                    let len = u.len();
                    if len <= 0.0 || (d.cross(u) / (dl * len)).abs() > 1e-9 {
                        continue;
                    }
                    let u = v2(u.x / len, u.y / len);
                    let n = v2(-u.y, u.x);
                    let t = (p - a).dot(n);
                    if (t - lo).abs() <= EPS || (t - hi).abs() <= EPS {
                        let (s0, s1) = span(a, b);
                        if s1 - s0 > EPS {
                            out.push(Boundary::Wall(wid));
                            wall_iv.push((s0, s1));
                        }
                    }
                }
                wall_iv.sort_by(|x, y| x.0.total_cmp(&y.0));
                for &k in near.iter().skip_while(|k| **k < nw) {
                    let (sid, a, b) = self.seps[(k - nw) as usize];
                    let u = b - a;
                    let len = u.len();
                    if len <= 0.0 || (d.cross(u) / (dl * len)).abs() > 1e-9 {
                        continue;
                    }
                    let u = v2(u.x / len, u.y / len);
                    if (p - a).dot(v2(-u.y, u.x)).abs() > EPS {
                        continue;
                    }
                    let (s0, s1) = span(a, b);
                    // The part of a separator not covered by a wall (a wall takes priority).
                    let mut free = 0.0;
                    let mut cur = s0;
                    for &(w0, w1) in &wall_iv {
                        if w1 <= cur {
                            continue;
                        }
                        if w0 >= s1 {
                            break;
                        }
                        free += (w0.min(s1) - cur).max(0.0);
                        cur = cur.max(w1);
                    }
                    free += (s1 - cur).max(0.0);
                    if free > EPS {
                        out.push(Boundary::Sep(sid));
                    }
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Box of the segment a-b grown by `r`: [x0, y0, x1, y1].
fn grow(a: V2, b: V2, r: f64) -> [f64; 4] {
    [a.x.min(b.x) - r, a.y.min(b.y) - r, a.x.max(b.x) + r, a.y.max(b.y) + r]
}

/// Grid cells of a box; `None` when it is not finite or out of range.
fn cells(b: &[f64; 4], cell: f64) -> Option<((i64, i64), (i64, i64))> {
    if !b.iter().all(|v| v.is_finite() && v.abs() / cell < 1e6) {
        return None;
    }
    let c = |v: f64| (v / cell).floor() as i64;
    Some(((c(b[0]), c(b[1])), (c(b[2]), c(b[3]))))
}

impl Model {
    fn boundary_index(&self, level: i64) -> Result<BoundaryIndex, Error> {
        // (id, a, b, lower and upper faces along the normal to the left of the axis)
        let mut walls: Vec<Wall> = vec![];
        {
            let mut st = self.db.prepare(
                "SELECT w.id,w.ax,w.ay,w.bx,w.by,w.offset0,                  (SELECT COALESCE(SUM(thickness),0) FROM wall_type_layer l WHERE l.wtype=w.wtype)                  FROM wall w WHERE w.level=?1 ORDER BY w.id",
            )?;
            let rows = st.query_map([level], |r| {
                let total: f64 = r.get(6)?;
                let off0: Option<f64> = r.get(5)?;
                let lo = off0.unwrap_or(-total / 2.0);
                Ok((
                    r.get(0)?,
                    v2(r.get(1)?, r.get(2)?),
                    v2(r.get(3)?, r.get(4)?),
                    lo,
                    lo + total,
                ))
            })?;
            for w in rows {
                walls.push(w?);
            }
        }
        Ok(BoundaryIndex::new(walls, self.room_seps(level)?))
    }

    /// What bounds a room: the walls and separators whose faces carry the outline edges
    /// (ascending: walls first, then separators). Empty if not enclosed.
    pub fn room_boundaries(&self, id: i64) -> Result<Vec<Boundary>, Error> {
        let Some(q) = self.room_quantities(id)? else {
            return Ok(vec![]);
        };
        let level: i64 = self
            .db
            .query_row("SELECT level FROM room WHERE id=?1", [id], |r| r.get(0))
            .map_err(|_| Error::Invalid(format!("no such room {id}")))?;
        Ok(self.boundary_index(level)?.of(&q.rings))
    }

    /// [`Model::room_boundaries`] of the given rooms, one index per level they lie on. A room that
    /// is not enclosed, or does not exist, is absent.
    pub fn room_boundaries_of(&self, ids: &[i64]) -> Result<BTreeMap<i64, Vec<Boundary>>, Error> {
        let mut out = BTreeMap::new();
        let mut index: BTreeMap<i64, BoundaryIndex> = BTreeMap::new();
        for &id in ids {
            let Some(q) = self.room_quantities(id)? else {
                continue;
            };
            let Ok(level) = self
                .db
                .query_row("SELECT level FROM room WHERE id=?1", [id], |r| r.get::<_, i64>(0))
            else {
                continue;
            };
            if !index.contains_key(&level) {
                index.insert(level, self.boundary_index(level)?);
            }
            out.insert(id, index[&level].of(&q.rings));
        }
        Ok(out)
    }

    /// [`Model::room_boundaries`] of every enclosed room of a level, from one index. Rooms that are
    /// not enclosed are absent.
    pub fn room_boundaries_on_level(&self, level: i64) -> Result<BTreeMap<i64, Vec<Boundary>>, Error> {
        let ids: Vec<i64> = {
            let mut st = self.db.prepare("SELECT id FROM room WHERE level=?1 ORDER BY id")?;
            let rows = st.query_map([level], |r| r.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut out = BTreeMap::new();
        let mut index = None;
        for id in ids {
            if let Some(q) = self.room_quantities(id)? {
                if index.is_none() {
                    index = Some(self.boundary_index(level)?);
                }
                if let Some(ix) = &index {
                    out.insert(id, ix.of(&q.rings));
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerSpec, RoomSpec, WallSpec};

    /// `nx` x `ny` rooms of 6 x 5 m in a grid of single walls; returns the model, the level, the rooms.
    fn grid(nx: usize, ny: usize) -> (Model, i64, Vec<i64>) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L0", 0.0).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
        let at = |i: usize, j: usize| (i as f64 * 6.0, j as f64 * 5.0);
        let wall = |a, b| WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let mut ws = vec![];
        for j in 0..=ny {
            for i in 0..nx {
                ws.push(wall(at(i, j), at(i + 1, j)));
            }
        }
        for i in 0..=nx {
            for j in 0..ny {
                ws.push(wall(at(i, j), at(i, j + 1)));
            }
        }
        m.add_walls(&ws).unwrap();
        let rooms: Vec<RoomSpec> = (0..nx)
            .flat_map(|i| (0..ny).map(move |j| (i, j)))
            .map(|(i, j)| RoomSpec {
                level: lv,
                name: "R".into(),
                number: format!("{}", i * ny + j),
                point: ((i as f64 + 0.5) * 6.0, (j as f64 + 0.5) * 5.0),
                height: 3.0,
            })
            .collect();
        let ids = m.add_rooms(&rooms).unwrap();
        (m, lv, ids)
    }

    #[test]
    fn every_room_of_a_grid_is_bounded_by_its_four_walls_from_one_index() {
        let (m, lv, ids) = grid(8, 6);
        let all = m.room_boundaries_on_level(lv).unwrap();
        assert_eq!(all.len(), ids.len());
        for id in &ids {
            let b = &all[id];
            assert_eq!(b.len(), 4, "room {id}: {b:?}");
            assert!(b.iter().all(|x| matches!(x, Boundary::Wall(_))));
            assert_eq!(*b, m.room_boundaries(*id).unwrap(), "room {id}");
        }
    }

    /// The edge of a room meets the few walls near it, not every wall of the level: the cost of the
    /// boundaries of all rooms grows with the rooms, not with rooms times walls.
    #[test]
    fn an_edge_looks_at_the_walls_near_it_only() {
        let (m, lv, ids) = grid(12, 10);
        let ix = m.boundary_index(lv).unwrap();
        let walls = ix.walls.len();
        assert_eq!(walls, 13 * 10 + 11 * 12);
        let q = m.room_quantities(ids[ids.len() / 2]).unwrap().unwrap();
        for ring in &q.rings {
            for i in 0..ring.len() {
                let (p, e) = (ring[i], ring[(i + 1) % ring.len()]);
                let n = ix.near(grow(v2(p.0, p.1), v2(e.0, e.1), EPS)).len();
                assert!(n <= 24, "an edge looks at {n} of {walls} walls");
            }
        }
    }

    /// Four times the rooms and walls cost about four times the time (an index per level), not
    /// sixteen times (every edge against every wall, a level read once per room).
    #[test]
    fn the_boundaries_of_a_level_grow_linearly_with_its_rooms() {
        let secs = |n: usize| {
            let (m, lv, ids) = grid(n, n);
            (0..3)
                .map(|_| {
                    let t = web_time::Instant::now();
                    let all = m.room_boundaries_on_level(lv).unwrap();
                    assert_eq!(all.len(), ids.len());
                    t.elapsed().as_secs_f64()
                })
                .fold(f64::MAX, f64::min)
        };
        let (small, big) = (secs(16), secs(32));
        assert!(big <= small * 9.0 + 0.05, "16x16 rooms {small:.3} s, 32x32 rooms {big:.3} s");
    }

    /// The index gives what every edge against every wall gives: grid rooms, a room cut by a
    /// separator, a diagonal room, collinear walls that merge into one outline edge.
    #[test]
    fn the_index_agrees_with_every_edge_against_every_wall() {
        let (mut m, lv, mut ids) = grid(6, 5);
        let wt = m.add_wall_type("D", &[LayerSpec { material: "c".into(), thickness: 0.3 }]).unwrap();
        let wall = |a, b| WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        // a diagonal room, its long side made of two collinear walls
        m.add_walls(&[
            wall((60.0, 0.0), (65.0, 5.0)),
            wall((65.0, 5.0), (70.0, 10.0)),
            wall((70.0, 10.0), (60.0, 10.0)),
            wall((60.0, 10.0), (60.0, 0.0)),
        ])
        .unwrap();
        ids.extend(
            m.add_rooms(&[RoomSpec { level: lv, name: "D".into(), number: "D".into(), point: (62.0, 7.0), height: 3.0 }])
                .unwrap(),
        );
        m.add_room_sep(&SepSpec { level: lv, a: (3.0, 0.1), b: (3.0, 4.9) }).unwrap();
        m.add_room_sep(&SepSpec { level: lv, a: (6.0, 5.0), b: (12.0, 5.0) }).unwrap();
        let ix = m.boundary_index(lv).unwrap();
        let all: Vec<u32> = (0..(ix.walls.len() + ix.seps.len()) as u32).collect();
        let brute = BoundaryIndex { always: all, grid: HashMap::new(), ..m.boundary_index(lv).unwrap() };
        let fast = m.room_boundaries_on_level(lv).unwrap();
        assert!(!fast.is_empty());
        for id in ids {
            let Some(q) = m.room_quantities(id).unwrap() else { continue };
            let want = brute.of(&q.rings);
            assert_eq!(fast[&id], want, "room {id}");
        }
    }
}
