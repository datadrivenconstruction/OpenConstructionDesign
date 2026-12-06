// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Clear distances of a door or window along its straight wall: from each jamb to the nearest
//! reference on that side (the wall end, the centre line of a wall joined into this one, or the
//! jamb of the next opening), and the edit that sets one of them by sliding the opening.
//! The plan's temporary dimensions and any other caller read and write through these two.

use crate::{Error, Model, OpeningSpec};
use rusqlite::params;

type P = (f64, f64);

/// How near a wall end must lie to the host axis to count as joined into it, metres.
const ON_AXIS: f64 = 1e-4;
const EPS: f64 = 1e-9;

/// What the distance runs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapRef {
    WallEnd,
    /// Centre line of a wall whose end is joined into the host (a T junction).
    JoinedWall(i64),
    /// The near jamb of another opening in the same wall.
    Opening(i64),
}

/// One distance: `side` 0 from the start jamb back towards the wall start, 1 from the end jamb
/// on towards the wall end. Points lie on the host axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpeningGap {
    pub side: u8,
    pub jamb: P,
    pub to: P,
    pub value: f64,
    pub what: GapRef,
}

struct Host {
    wall: i64,
    a: P,
    u: P,
    len: f64,
    spec: OpeningSpec,
}

fn host(m: &Model, id: i64) -> Result<Option<Host>, Error> {
    let (wall, spec): (i64, OpeningSpec) = m
        .db
        .query_row(
            "SELECT wall, along, width, sill, height, kind FROM opening WHERE id=?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    OpeningSpec { along: r.get(1)?, width: r.get(2)?, sill: r.get(3)?, height: r.get(4)?, kind: r.get(5)? },
                ))
            },
        )
        .map_err(|_| Error::Invalid(format!("no such opening {id}")))?;
    let (a, b): (P, P) = m.db.query_row(
        "SELECT ax, ay, bx, by FROM wall WHERE id=?1",
        [wall],
        |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))),
    )?;
    let bulge = m.wall_bulge(wall)?;
    let d = (b.0 - a.0, b.1 - a.1);
    let len = d.0.hypot(d.1);
    if bulge.abs() > EPS || len < 1e-9 {
        return Ok(None);
    }
    Ok(Some(Host { wall, a, u: (d.0 / len, d.1 / len), len, spec }))
}

/// Positions along the host (from its start) of every reference, with what each one is.
fn refs(m: &Model, id: i64, h: &Host) -> Result<Vec<(f64, f64, GapRef)>, Error> {
    // (position seen from an opening before it, position seen from one after it, what)
    let mut out = vec![(0.0, 0.0, GapRef::WallEnd), (h.len, h.len, GapRef::WallEnd)];
    let mut st = m.db.prepare_cached("SELECT id, along, width FROM opening WHERE wall=?1 AND id<>?2")?;
    for r in st.query_map(params![h.wall, id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?)))? {
        let (o, along, width) = r?;
        out.push((along, along + width, GapRef::Opening(o)));
    }
    let mut st = m.db.prepare_cached(
        "SELECT id, ax, ay, bx, by FROM wall WHERE id<>?1 AND level=(SELECT level FROM wall WHERE id=?1)",
    )?;
    for r in st.query_map([h.wall], |r| Ok((r.get::<_, i64>(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?))))? {
        let (w, p, q): (i64, P, P) = r?;
        for e in [p, q] {
            let s = (e.0 - h.a.0) * h.u.0 + (e.1 - h.a.1) * h.u.1;
            let off = (e.0 - h.a.0) * -h.u.1 + (e.1 - h.a.1) * h.u.0;
            if off.abs() <= ON_AXIS && s > ON_AXIS && s < h.len - ON_AXIS {
                out.push((s, s, GapRef::JoinedWall(w)));
            }
        }
    }
    Ok(out)
}

fn at(h: &Host, s: f64) -> P {
    (h.a.0 + h.u.0 * s, h.a.1 + h.u.1 * s)
}

fn gaps_of(h: &Host, refs: &[(f64, f64, GapRef)]) -> Vec<OpeningGap> {
    let (s0, s1) = (h.spec.along, h.spec.along + h.spec.width);
    let before = refs
        .iter()
        .filter(|r| r.1 <= s0 + EPS)
        .max_by(|x, y| x.1.total_cmp(&y.1))
        .map(|r| OpeningGap { side: 0, jamb: at(h, s0), to: at(h, r.1), value: s0 - r.1, what: r.2 });
    let after = refs
        .iter()
        .filter(|r| r.0 >= s1 - EPS)
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|r| OpeningGap { side: 1, jamb: at(h, s1), to: at(h, r.0), value: r.0 - s1, what: r.2 });
    before.into_iter().chain(after).collect()
}

impl Model {
    /// The two clear distances of an opening along its wall (fewer when a side has no
    /// reference). Empty for an opening in an arc wall.
    pub fn opening_gaps(&self, id: i64) -> Result<Vec<OpeningGap>, Error> {
        if id >= 0 {
            return Ok(vec![]);
        }
        let Some(h) = host(self, id)? else {
            return Ok(vec![]);
        };
        let r = refs(self, id, &h)?;
        Ok(gaps_of(&h, &r))
    }

    /// Slides the opening along its wall so that distance `side` becomes `value` (the width
    /// stays): one operation, one undo step. Refused with a reason and nothing changed when
    /// the value is not a finite non-negative length, the opening would leave its wall or
    /// would overlap another opening.
    pub fn set_opening_gap(&mut self, id: i64, side: u8, value: f64) -> Result<(), Error> {
        if id >= 0 {
            return Err(Error::Invalid(format!("opening {id}: not available {side} {value}")));
        }
        if !(value.is_finite() && value >= 0.0) {
            return Err(Error::Invalid(format!("opening {id}: the distance must be zero or more, got {value}")));
        }
        let h = host(self, id)?.ok_or_else(|| Error::Invalid(format!("opening {id}: its wall is curved")))?;
        let g = gaps_of(&h, &refs(self, id, &h)?)
            .into_iter()
            .find(|g| g.side == side)
            .ok_or_else(|| Error::Invalid(format!("opening {id}: no distance on side {side}")))?;
        let mut spec = h.spec.clone();
        spec.along += if side == 0 { value - g.value } else { g.value - value };
        let n: i64 = self.db.query_row(
            "SELECT count(*) FROM opening WHERE wall=?1 AND id<>?2 AND along < ?4 AND along + width > ?3",
            params![h.wall, id, spec.along + 1e-6, spec.along + spec.width - 1e-6],
            |r| r.get(0),
        )?;
        if n > 0 {
            return Err(Error::Invalid(format!("opening {id} would overlap another opening")));
        }
        self.update_opening(id, &spec)
    }
}

#[cfg(test)]
mod tests {
    use crate::{LayerSpec, Model, OpeningSpec, WallSpec};

    struct F {
        m: Model,
        lv: i64,
        wt: i64,
    }

    fn fx() -> F {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
        F { m, lv, wt }
    }

    impl F {
        fn wall(&mut self, a: (f64, f64), b: (f64, f64)) -> i64 {
            let s = WallSpec { a, b, level: self.lv, base_offset: 0.0, height: 3.0, wall_type: self.wt, offset0: None };
            self.m.add_wall(&s).unwrap()
        }
        fn open(&mut self, wall: i64, kind: &str, along: f64, width: f64) -> i64 {
            let o = OpeningSpec { along, width, sill: 0.0, height: 2.0, kind: kind.into() };
            self.m.add_opening(wall, &o).unwrap()
        }
        fn along(&self, id: i64) -> f64 {
            self.m.sql().query_row("SELECT along FROM opening WHERE id=?1", [id], |r| r.get(0)).unwrap()
        }
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    }

    /// An 8 m wall with L corners, a wall joined into it at 6 m, a window at 1.0..2.2 and a
    /// door at 3.0..3.9.
    fn house() -> (F, i64, i64, i64) {
        let mut f = fx();
        let host = f.wall((0.0, 0.0), (8.0, 0.0));
        f.wall((8.0, 0.0), (8.0, 5.0));
        f.wall((0.0, 5.0), (0.0, 0.0));
        f.wall((6.0, 0.0), (6.0, 4.0));
        let win = f.open(host, "window", 1.0, 1.2);
        let door = f.open(host, "door", 3.0, 0.9);
        (f, host, win, door)
    }

    #[test]
    fn a_door_measures_to_the_next_opening_and_to_the_joined_wall() {
        let (f, _, win, door) = house();
        let g = f.m.opening_gaps(door).unwrap();
        assert_eq!(g.len(), 2);
        close(g[0].value, 0.8);
        assert_eq!(g[0].what, super::GapRef::Opening(win));
        close(g[0].jamb.0, 3.0);
        close(g[0].to.0, 2.2);
        close(g[1].value, 2.1);
        assert!(matches!(g[1].what, super::GapRef::JoinedWall(_)));
        close(g[1].to.0, 6.0);
        // the window: the wall start on one side, the door on the other
        let w = f.m.opening_gaps(win).unwrap();
        close(w[0].value, 1.0);
        assert_eq!(w[0].what, super::GapRef::WallEnd);
        close(w[1].value, 0.8);
    }

    #[test]
    fn setting_a_distance_slides_the_opening_in_one_undo_step() {
        let (mut f, _, _, door) = house();
        f.m.set_opening_gap(door, 1, 1.0).unwrap();
        close(f.along(door), 4.1);
        close(f.m.opening_gaps(door).unwrap()[1].value, 1.0);
        f.m.set_opening_gap(door, 0, 0.5).unwrap();
        close(f.along(door), 2.7);
        f.m.undo().unwrap();
        close(f.along(door), 4.1);
        f.m.undo().unwrap();
        close(f.along(door), 3.0);
    }

    #[test]
    fn a_distance_that_breaks_the_wall_is_refused_and_nothing_changes() {
        let (mut f, _, _, door) = house();
        for (side, v) in [(1, 4.0), (0, -0.5), (0, f64::NAN), (0, 9.0)] {
            assert!(f.m.set_opening_gap(door, side, v).is_err(), "{side} {v}");
            close(f.along(door), 3.0);
        }
    }

    #[test]
    fn an_opening_in_an_arc_wall_has_no_distances() {
        let mut f = fx();
        let w = f.wall((0.0, 0.0), (8.0, 0.0));
        let d = f.open(w, "door", 3.0, 0.9);
        f.m.set_wall_bulge(w, 0.2).unwrap();
        assert!(f.m.opening_gaps(d).unwrap().is_empty());
        assert!(f.m.set_opening_gap(d, 0, 1.0).is_err());
    }
}
