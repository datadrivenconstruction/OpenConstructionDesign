// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which way a door or window faces, independent of how its wall was drawn: the room the leaf
//! opens into, the room behind it, and the compass sides (by true north) of swing and hinges.

use crate::true_north::{plan_dir, side_dir};
use crate::{Error, Model};
use ddc_geom::{v2, V2};

pub const HAND_SIDES: [&str; 4] = ["north", "south", "east", "west"];

/// One door or window as a plan shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpeningHand {
    pub id: i64,
    pub level: i64,
    pub door: bool,
    /// The room the leaf opens into; None when that side has no room.
    pub to_room: Option<i64>,
    /// The room on the other side.
    pub from_room: Option<i64>,
    pub opens: &'static str,
    pub hinge: &'static str,
}

/// An opening in its wall: middle of the axis, unit direction there, wall thickness.
#[derive(Clone, Copy, Debug)]
pub struct OpeningFrame {
    pub level: i64,
    pub mid: V2,
    pub along: V2,
    pub thick: f64,
}

impl OpeningFrame {
    /// The unit normal to the left of the wall axis, the side an unflipped leaf opens to.
    pub fn left(&self) -> V2 {
        v2(-self.along.y, self.along.x)
    }
}

struct RoomRings {
    id: i64,
    level: i64,
    rings: Vec<Vec<(f64, f64)>>,
}

/// The rooms and the true north of a model, read once for any number of openings.
pub struct HandSite {
    rooms: Vec<RoomRings>,
    north: f64,
}

/// Even-odd over all rings, so a hole is outside.
fn inside(rings: &[Vec<(f64, f64)>], p: V2) -> bool {
    let mut odd = false;
    for r in rings {
        for i in 0..r.len() {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            if (a.1 > p.y) != (b.1 > p.y) && p.x < a.0 + (p.y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                odd = !odd;
            }
        }
    }
    odd
}

impl HandSite {
    /// The plan direction of a compass side.
    pub fn dir(&self, side: &str) -> Option<V2> {
        let p = plan_dir(self.north, side_dir(side)?);
        Some(v2(p.0, p.1))
    }

    /// The compass side nearest the plan direction `d`.
    pub fn side_of(&self, d: V2) -> &'static str {
        let dot = |s: &str| self.dir(s).map_or(f64::MIN, |v| v.x * d.x + v.y * d.y);
        HAND_SIDES.iter().copied().fold("north", |best, s| if dot(s) > dot(best) + 1e-9 { s } else { best })
    }

    /// The room beside the opening: `sign` 1 left of the wall, -1 right of it.
    pub fn beside(&self, f: &OpeningFrame, sign: f64) -> Option<i64> {
        let p = f.mid + f.left() * (sign * (f.thick + 0.1));
        self.rooms.iter().find(|r| r.level == f.level && inside(&r.rings, p)).map(|r| r.id)
    }
}

impl Model {
    pub fn hand_site(&self) -> Result<HandSite, Error> {
        let mut st = self.db.prepare("SELECT id, level FROM room ORDER BY id")?;
        let ids: Vec<(i64, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let mut rooms = vec![];
        for (id, level) in ids {
            let rings = self.room_quantities(id)?.map(|q| q.rings).unwrap_or_default();
            rooms.push(RoomRings { id, level, rings });
        }
        Ok(HandSite { rooms, north: self.true_north_deg() })
    }

    /// Where door or window `id` stands; a wall on an arc is taken at the opening's middle.
    pub fn opening_frame(&self, id: i64) -> Result<OpeningFrame, Error> {
        let q = "SELECT o.along, o.width, w.level, w.ax, w.ay, w.bx, w.by, w.bulge, \
                 COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype),0) \
                 FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1";
        let (at, width, level, a, b, bulge, thick) = self.db.query_row(q, [id], |r| {
            let n = |i: usize| r.get::<_, f64>(i);
            Ok((n(0)?, n(1)?, r.get::<_, i64>(2)?, v2(n(3)?, n(4)?), v2(n(5)?, n(6)?), n(7)?, n(8)?))
        })?;
        let s = at + width / 2.0;
        let (mid, along) = match ddc_geom::arc::ArcAxis::new(a, b, bulge, ddc_geom::Tol::default()) {
            Ok(arc) if bulge != 0.0 => (arc.point_at(s), arc.tangent_at(s)),
            _ => {
                let u = (b - a) * (1.0 / (b - a).len().max(1e-9));
                (a + u * s, u)
            }
        };
        Ok(OpeningFrame { level, mid, along, thick })
    }

    /// Door or window `id` as a plan shows it; None for an empty opening.
    pub fn opening_hand(&self, site: &HandSite, id: i64) -> Result<Option<OpeningHand>, Error> {
        let kind: String = self.db.query_row("SELECT kind FROM opening WHERE id=?1", [id], |r| r.get(0))?;
        if kind == "void" {
            return Ok(None);
        }
        let f = self.opening_frame(id)?;
        let s = self.opening_swing(id)?;
        let sign = if s.side { -1.0 } else { 1.0 };
        Ok(Some(OpeningHand {
            id,
            level: f.level,
            door: kind == "door",
            to_room: site.beside(&f, sign),
            from_room: site.beside(&f, -sign),
            opens: site.side_of(f.left() * sign),
            hinge: site.side_of(if s.hinge { f.along } else { f.along * -1.0 }),
        }))
    }

    /// Every door and window of the model, by id.
    pub fn opening_hands(&self) -> Result<Vec<OpeningHand>, Error> {
        let site = self.hand_site()?;
        let mut st = self.db.prepare("SELECT o.id FROM opening o JOIN wall w ON w.id=o.wall ORDER BY o.id")?;
        let ids: Vec<i64> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let mut out = vec![];
        for id in ids {
            out.extend(self.opening_hand(&site, id)?);
        }
        Ok(out)
    }
}
