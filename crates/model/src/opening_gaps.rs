// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Clear distances of a door or window along its wall (on an arc along its axis): from each jamb to the nearest
//! reference on that side (the wall end, the centre line of a wall joined into this one, or the
//! jamb of the next opening), and the edit that sets one of them by sliding the opening.
//! The plan's temporary dimensions and any other caller read and write through these two.

use crate::{Error, Model, ModifyError, OpeningSpec};
use ddc_geom::{arc::ArcAxis, v2};
use rusqlite::{params, Connection, OptionalExtension};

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
    /// Unit direction of the wall, start to end, at `jamb` and at `to`.
    pub along: [P; 2],
    /// Bulge of the axis from `jamb` to `to`; 0 in a straight wall.
    pub bulge: f64,
    pub value: f64,
    pub what: GapRef,
}

/// How far a head may pass the wall top before it is refused or reported, metres.
pub const TOP_EPS: f64 = 1e-6;

/// How far the head of `o` stands above the top of `wall` as it is now, over the whole width of the
/// hole, metres; zero or less under it. On an arc the hole reaches past the opening by its margin.
pub(crate) fn above_top(db: &Connection, wall: i64, o: &OpeningSpec) -> Result<f64, Error> {
    let row: Option<(f64, Option<String>)> = db
        .query_row("SELECT height, top_profile FROM wall WHERE id=?1", [wall], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((height, text)) = row else { return Ok(f64::NEG_INFINITY) };
    let Some(top) = text.as_deref().and_then(crate::walls::parse_top_profile) else {
        return Ok(o.sill + o.height - height);
    };
    let e = crate::walls::arc_and_faces(db, wall)?.map_or(0.0, |(ax, o0, o1)| ax.opening_margin(o.width, o0, o1));
    // a wall leaning up to its roof carries the opening along its surface
    let head = ddc_geom::wall_lean::head_z(&crate::walls::effective_lean(db, wall, true)?, o.sill, o.height);
    Ok(head - ddc_geom::top::min_height(&top, o.along - e, o.along + o.width + e))
}

/// The one upper limit of an opening: refuses `o` in `wall` when its head comes above the wall top
/// over its width. The stored opening `id` that already stands above may change while it goes no
/// further above, and where a roof cut the wall the roof decides (see [`roof_makes_way`]).
pub(crate) fn under_top(db: &Connection, wall: i64, id: Option<i64>, o: &OpeningSpec) -> Result<(), Error> {
    let over = above_top(db, wall, o)?;
    if over <= TOP_EPS {
        return Ok(());
    }
    if let Some(id) = id {
        let was: Option<OpeningSpec> = db
            .query_row("SELECT along, width, sill, height, kind FROM opening WHERE id=?1 AND wall=?2", [id, wall], |r| {
                Ok(OpeningSpec { along: r.get(0)?, width: r.get(1)?, sill: r.get(2)?, height: r.get(3)?, kind: r.get(4)? })
            })
            .optional()?;
        if let Some(was) = was {
            if over <= above_top(db, wall, &was)? + TOP_EPS {
                return Ok(());
            }
        }
    }
    let auto: bool = db.query_row("SELECT coalesce(top_auto, 0)=1 FROM wall WHERE id=?1", [wall], |r| r.get(0))?;
    if auto && roof_makes_way(db, wall, id, o)? {
        return Ok(());
    }
    Err(Error::OpeningOutsideHost { kind: "wall", host: wall })
}

/// Whether the wall stands up over `o` past its roof: the top is worked out with the opening in
/// place, and all of it is taken back.
fn roof_makes_way(db: &Connection, wall: i64, id: Option<i64>, o: &OpeningSpec) -> Result<bool, Error> {
    let tried = || -> Result<bool, Error> {
        let left = match id {
            Some(id) => crate::roof_auto::opening_leaves(db, id)?,
            None => None,
        };
        let id = match id {
            Some(id) => {
                db.execute(
                    "UPDATE opening SET wall=?2, along=?3, width=?4, sill=?5, height=?6 WHERE id=?1",
                    params![id, wall, o.along, o.width, o.sill, o.height],
                )?;
                id
            }
            None => {
                db.execute(
                    "INSERT INTO opening(wall,along,width,sill,height,kind) VALUES (?1,?2,?3,?4,?5,?6)",
                    params![wall, o.along, o.width, o.sill, o.height, o.kind],
                )?;
                db.last_insert_rowid()
            }
        };
        crate::roof_auto::sync_openings(db, crate::ops::Inv::default(), [id], left)?;
        Ok(above_top(db, wall, o)? <= TOP_EPS)
    };
    db.execute_batch("SAVEPOINT opening_top")?;
    let fits = tried();
    db.execute_batch("ROLLBACK TO opening_top; RELEASE opening_top")?;
    fits
}

struct Host {
    wall: i64,
    a: P,
    u: P,
    len: f64,
    arc: Option<ArcAxis>,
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
    let arc = crate::walls::arc_and_faces(&m.db, wall)?.map(|x| x.0);
    let d = (b.0 - a.0, b.1 - a.1);
    let chord = d.0.hypot(d.1);
    if chord < 1e-9 {
        return Ok(None);
    }
    let len = arc.as_ref().map_or(chord, ArcAxis::length);
    Ok(Some(Host { wall, a, u: (d.0 / chord, d.1 / chord), len, arc, spec }))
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
            let (s, off) = match &h.arc {
                Some(x) => (x.param_of(v2(e.0, e.1)), (v2(e.0, e.1) - x.center).len() - x.radius),
                None => (
                    (e.0 - h.a.0) * h.u.0 + (e.1 - h.a.1) * h.u.1,
                    (e.0 - h.a.0) * -h.u.1 + (e.1 - h.a.1) * h.u.0,
                ),
            };
            if off.abs() <= ON_AXIS && s > ON_AXIS && s < h.len - ON_AXIS {
                out.push((s, s, GapRef::JoinedWall(w)));
            }
        }
    }
    Ok(out)
}

fn at(h: &Host, s: f64) -> P {
    match &h.arc {
        Some(x) => {
            let p = x.point_at(s);
            (p.x, p.y)
        }
        None => (h.a.0 + h.u.0 * s, h.a.1 + h.u.1 * s),
    }
}

fn dir(h: &Host, s: f64) -> P {
    h.arc.as_ref().map_or(h.u, |x| {
        let t = x.tangent_at(s);
        (t.x, t.y)
    })
}

/// The distance from the jamb at `s` to the reference at `r`.
fn gap(h: &Host, side: u8, s: f64, r: f64, what: GapRef) -> OpeningGap {
    let bulge = h.arc.as_ref().map_or(0.0, |x| ((r - s) / x.radius * x.sigma() / 4.0).tan());
    let along = [dir(h, s), dir(h, r)];
    OpeningGap { side, jamb: at(h, s), to: at(h, r), along, bulge, value: (r - s).abs(), what }
}

fn gaps_of(h: &Host, refs: &[(f64, f64, GapRef)]) -> Vec<OpeningGap> {
    let (s0, s1) = (h.spec.along, h.spec.along + h.spec.width);
    let before = refs
        .iter()
        .filter(|r| r.1 <= s0 + EPS)
        .max_by(|x, y| x.1.total_cmp(&y.1))
        .map(|r| gap(h, 0, s0, r.1, r.2));
    let after = refs
        .iter()
        .filter(|r| r.0 >= s1 - EPS)
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|r| gap(h, 1, s1, r.0, r.2));
    before.into_iter().chain(after).collect()
}

impl Model {
    /// The two clear distances of an opening along its wall (fewer when a side has no
    /// reference); in an arc wall the lengths of its axis.
    pub fn opening_gaps(&self, id: i64) -> Result<Vec<OpeningGap>, Error> {
        let Some(h) = host(self, id)? else {
            return Ok(vec![]);
        };
        let r = refs(self, id, &h)?;
        Ok(gaps_of(&h, &r))
    }

    /// Refuses `o` in `wall` when its head comes above the sloped top of the wall over its width;
    /// `id` is the stored opening it was, which may stay as far above as it is. The flat top of
    /// any other wall is the business of [`Self::opening_fits`].
    pub fn opening_under_top(&self, wall: i64, id: Option<i64>, o: &OpeningSpec) -> Result<(), Error> {
        if !matches!(self.wall_top_profile(wall), Ok(Some(_))) {
            return Ok(());
        }
        under_top(&self.db, wall, id, o)
    }

    /// Refuses `o` for opening `id` when it would cover an opening of its wall that the stored
    /// one does not. `along_with`: openings changed the same way, left out.
    pub fn opening_free(&self, id: i64, o: &OpeningSpec, along_with: &[i64]) -> Result<(), Error> {
        let mut st = self.db.prepare_cached(
            "SELECT o.id FROM opening m JOIN opening o ON o.wall=m.wall AND o.id<>m.id WHERE m.id=?1 \
             AND o.along < ?3 AND o.along+o.width > ?2 AND o.sill < ?5 AND o.sill+o.height > ?4 \
             AND NOT (o.along < m.along+m.width-1e-6 AND m.along < o.along+o.width-1e-6 \
             AND o.sill < m.sill+m.height-1e-6 AND m.sill < o.sill+o.height-1e-6) ORDER BY o.id",
        )?;
        let (s, z) = (o.along + 1e-6, o.sill + 1e-6);
        let q = params![id, s, o.along + o.width - 1e-6, z, o.sill + o.height - 1e-6];
        for other in st.query_map(q, |r| r.get::<_, i64>(0))? {
            let other = other?;
            if !along_with.contains(&other) {
                return Err(Error::Modify(ModifyError::OpeningOverlap(id, other)));
            }
        }
        Ok(())
    }

    /// Slides the opening along its wall so that distance `side` becomes `value` (the width
    /// stays): one operation, one undo step. Refused with a reason and nothing changed when
    /// the value is not a finite non-negative length, the opening would leave its wall or
    /// would overlap another opening.
    pub fn set_opening_gap(&mut self, id: i64, side: u8, value: f64) -> Result<(), Error> {
        if !(value.is_finite() && value >= 0.0) {
            return Err(Error::Invalid(format!("opening {id}: the distance must be zero or more, got {value}")));
        }
        let h = host(self, id)?.ok_or_else(|| Error::Invalid(format!("opening {id}: its wall has no length")))?;
        let g = gaps_of(&h, &refs(self, id, &h)?)
            .into_iter()
            .find(|g| g.side == side)
            .ok_or_else(|| Error::Invalid(format!("opening {id}: no distance on side {side}")))?;
        let mut spec = h.spec.clone();
        spec.along += if side == 0 { value - g.value } else { g.value - value };
        let n: i64 = self.db.query_row(
            "SELECT count(*) FROM opening WHERE wall=?1 AND id<>?2 AND along < ?4 AND along + width > ?3 \
             AND sill < ?6 AND sill + height > ?5",
            params![
                h.wall,
                id,
                spec.along + 1e-6,
                spec.along + spec.width - 1e-6,
                spec.sill + 1e-6,
                spec.sill + spec.height - 1e-6
            ],
            |r| r.get(0),
        )?;
        if n > 0 {
            return Err(Error::Invalid(format!("opening {id} would overlap another opening")));
        }
        self.opening_under_top(h.wall, Some(id), &spec)?;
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

    /// The door is 2.0 high, the transom over 3.2..4.1 starts at 2.0; 2.1 to the joined wall.
    #[test]
    fn a_door_takes_a_distance_under_a_transom() {
        let (mut f, host, _, door) = house();
        let o = OpeningSpec { along: 3.2, width: 0.9, sill: 2.0, height: 0.6, kind: "window".into() };
        f.m.add_opening(host, &o).unwrap();
        close(f.m.opening_gaps(door).unwrap()[1].value, 2.1);
        f.m.set_opening_gap(door, 1, 2.0).unwrap();
        close(f.along(door), 3.1);
    }

    /// Half a circle of radius 4 about (4, 0), 4*pi long, through (4, -4) at its middle 2*pi,
    /// where a wall is joined. The window takes 1.0..2.2, the door 3.0..3.9 of the axis.
    #[test]
    fn an_opening_in_an_arc_wall_measures_along_the_axis() {
        use std::f64::consts::{PI, TAU};
        let mut f = fx();
        let w = f.wall((0.0, 0.0), (8.0, 0.0));
        f.m.set_wall_bulge(w, 1.0).unwrap();
        let spoke = f.wall((4.0, -4.0), (4.0, -9.0));
        let win = f.open(w, "window", 1.0, 1.2);
        let door = f.open(w, "door", 3.0, 0.9);
        let g = f.m.opening_gaps(door).unwrap();
        assert_eq!((g.len(), g[0].what, g[1].what), (2, super::GapRef::Opening(win), super::GapRef::JoinedWall(spoke)));
        close(g[0].value, 0.8);
        close(g[1].value, TAU - 3.9);
        // 2.2 of the axis is 0.55 rad past the start of the circle
        close(g[0].to.0, 4.0 - 4.0 * 0.55f64.cos());
        close(g[0].to.1, -4.0 * 0.55f64.sin());
        close(g[1].to.0, 4.0);
        close(g[1].to.1, -4.0);
        // at the middle the wall runs along +x; both runs are arcs of the same circle
        close(g[1].along[1].0, 1.0);
        close(g[1].bulge, ((TAU - 3.9) / 16.0).tan());
        close(g[0].bulge, -(0.8f64 / 16.0).tan());
        let e = f.m.opening_gaps(win).unwrap();
        assert_eq!(e[0].what, super::GapRef::WallEnd);
        close(e[0].value, 1.0);

        f.m.set_opening_gap(door, 1, 1.0).unwrap();
        close(f.along(door), TAU - 1.9);
        close(f.m.opening_gaps(door).unwrap()[1].value, 1.0);
        f.m.undo().unwrap();
        close(f.along(door), 3.0);
        // past the end of the wall: refused, nothing changes
        assert!(f.m.set_opening_gap(door, 0, 4.0 * PI).is_err());
        close(f.along(door), 3.0);
    }
}
