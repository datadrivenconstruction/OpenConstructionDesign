// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A floor and its walls. A new slab edge drawn on a wall's axis or face is linked to it
//! (`boundary_link`), and a wall standing on a floor follows the floor's height.

use std::collections::HashSet;

use ddc_geom::arc::ArcAxis;
use ddc_geom::math::{v2, Tol, V2};
use ddc_geom::sketch::{Sketch, SketchCurve};
use rusqlite::{params, Connection, OptionalExtension};

use crate::boundary_link::{EdgeLink, LinkFace};
use crate::ops::Inv;
use crate::{Error, Model, SketchHost, WallSide};

/// Distance within which an edge lies on a wall line and a wall base on a floor.
const NEAR: f64 = 1e-3;

/// What followed the last operations, for the status line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FloorFollow {
    /// Walls whose base moved with their floor.
    pub moved: Vec<i64>,
    /// Walls left alone because only part of them stands on the floor.
    pub partial: Vec<i64>,
    /// Walls left alone because an opening would not fit, or their top is drawn by hand.
    pub kept: Vec<i64>,
    /// (slab, wall): the outline could not follow the wall.
    pub blocked: Vec<(i64, i64)>,
}

impl FloorFollow {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// Outline of a slab as straight curves, outer ring first.
pub(crate) fn sketch_from_rings(db: &Connection, slab: i64) -> Result<Sketch, Error> {
    let mut curves = vec![];
    for ring in crate::slabs::rings(db, slab)? {
        for (k, &a) in ring.iter().enumerate() {
            let b = ring[(k + 1) % ring.len()];
            curves.push(SketchCurve::Line {
                a: v2(a.0, a.1),
                b: v2(b.0, b.1),
            });
        }
    }
    Ok(Sketch { curves })
}

struct Straight {
    id: i64,
    a: V2,
    u: V2,
    len: f64,
    t: f64,
    left: f64,
}

fn straight_walls(db: &Connection, level: i64) -> Result<Vec<Straight>, Error> {
    let mut st = db.prepare_cached(
        "SELECT w.id, w.ax, w.ay, w.bx, w.by, w.offset0, \
         (SELECT COALESCE(SUM(thickness), 0) FROM wall_type_layer l WHERE l.wtype = w.wtype) \
         FROM wall w WHERE w.level = ?1 AND COALESCE(w.bulge, 0) = 0",
    )?;
    let rows = st.query_map([level], |r| {
        let (a, b) = (v2(r.get(1)?, r.get(2)?), v2(r.get(3)?, r.get(4)?));
        let t: f64 = r.get(6)?;
        let left = r.get::<_, Option<f64>>(5)?.unwrap_or(t / 2.0);
        let len = (b - a).len();
        let u = if len > 0.0 { (b - a) * (1.0 / len) } else { v2(1.0, 0.0) };
        Ok(Straight { id: r.get(0)?, a, u, len, t, left })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

impl Straight {
    /// The link of edge `a`-`b` to this wall: axis first, then the faces.
    fn link(&self, edge: usize, a: V2, b: V2) -> Option<EdgeLink> {
        let n = v2(-self.u.y, self.u.x);
        let (da, db) = ((a - self.a).dot(n), (b - self.a).dot(n));
        if self.len < NEAR || (da - db).abs() > NEAR {
            return None;
        }
        // a corner on an outer face reaches past the axis end by up to the thickness
        let reach = self.t + NEAR;
        let along = |p: V2| (p - self.a).dot(self.u);
        if [a, b].iter().any(|&p| along(p) < -reach || along(p) > self.len + reach) {
            return None;
        }
        let faces = [
            (LinkFace::Axis, 0.0),
            (LinkFace::Left, self.left),
            (LinkFace::Right, self.left - self.t),
        ];
        let d = (da + db) / 2.0;
        faces
            .into_iter()
            .filter(|f| f.0 == LinkFace::Axis || self.t > 0.0)
            .find(|f| (d - f.1).abs() <= NEAR)
            .map(|(face, s)| EdgeLink {
                edge,
                wall: self.id,
                face,
                offset: d - s,
            })
    }
}

/// Links for the straight edges of `sk` that lie on exactly one wall of `level`; edges in
/// `skip` are left alone. The one rule for new slabs and for the command on old ones.
pub(crate) fn matching_links(
    db: &Connection,
    level: i64,
    sk: &Sketch,
    skip: &HashSet<usize>,
) -> Result<Vec<EdgeLink>, Error> {
    let walls = straight_walls(db, level)?;
    let mut out = vec![];
    for (i, c) in sk.curves.iter().enumerate() {
        let SketchCurve::Line { a, b } = *c else {
            continue;
        };
        if skip.contains(&i) {
            continue;
        }
        let mut fit = walls.iter().filter_map(|w| w.link(i, a, b));
        if let (Some(l), None) = (fit.next(), fit.next()) {
            out.push(l);
        }
    }
    Ok(out)
}

/// A new slab: links its edges to the walls under them.
pub(crate) fn link_new(db: &Connection, inv: Inv, slab: i64, level: i64) -> Result<Inv, Error> {
    let sk = sketch_from_rings(db, slab)?;
    let links = matching_links(db, level, &sk, &HashSet::new())?;
    if links.is_empty() {
        return Ok(inv);
    }
    crate::boundary_link::add_auto(db, inv, slab, &sk, &links)
}

/// Is `p` in the slab (outline and hole edges count as in)?
fn on_floor(p: V2, rings: &[Vec<(f64, f64)>]) -> bool {
    let mut inside = false;
    for ring in rings {
        for (k, &a) in ring.iter().enumerate() {
            let b = ring[(k + 1) % ring.len()];
            let (a, b) = (v2(a.0, a.1), v2(b.0, b.1));
            let d = b - a;
            let t = if d.dot(d) > 0.0 { ((p - a).dot(d) / d.dot(d)).clamp(0.0, 1.0) } else { 0.0 };
            if (p - (a + d * t)).len() <= NEAR {
                return true;
            }
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * d.x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Points along the base line: the ends, and the middle of every piece between outline crossings.
fn samples(a: V2, b: V2, bulge: f64, rings: &[Vec<(f64, f64)>]) -> Vec<V2> {
    if bulge != 0.0 {
        if let Ok(arc) = ArcAxis::new(a, b, bulge, Tol::default()) {
            let len = ddc_geom::arc::axis_length(a, b, bulge);
            return (0..=32).map(|k| arc.point_at(len * f64::from(k) / 32.0)).collect();
        }
    }
    let d = b - a;
    let mut cuts = vec![0.0, 1.0];
    for ring in rings {
        for (k, &p) in ring.iter().enumerate() {
            let q = ring[(k + 1) % ring.len()];
            let (p, q) = (v2(p.0, p.1), v2(q.0, q.1));
            let den = d.cross(q - p);
            if den.abs() > 1e-12 {
                let t = (p - a).cross(q - p) / den;
                let s = (p - a).cross(d) / den;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&s) {
                    cuts.push(t);
                }
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    let mids = cuts.windows(2).map(|w| (w[0] + w[1]) / 2.0);
    mids.chain([0.0, 1.0]).map(|t| a + d * t).collect()
}

/// One wall following its floor: the new base and height, and the sills that keep their level.
pub(crate) struct WallMove {
    pub wall: i64,
    pub base: f64,
    pub height: f64,
    pub sills: Vec<(i64, f64)>,
}

/// Walls standing on the top of a flat slab whose offset changes from its current one to
/// `offset`. `busy`: walls the same operation edits itself.
pub(crate) fn plan(
    db: &Connection,
    slab: i64,
    level: i64,
    offset: f64,
    busy: &HashSet<i64>,
    note: &mut FloorFollow,
) -> Result<Vec<WallMove>, Error> {
    let now: Option<(i64, f64, bool)> = db
        .query_row(
            "SELECT level, offset, slope IS NULL AND NOT EXISTS \
             (SELECT 1 FROM slab_shape s WHERE s.slab = slab.id) FROM slab WHERE id=?1",
            [slab],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((was_level, was, flat)) = now else {
        return Ok(vec![]);
    };
    let d = offset - was;
    if was_level != level || !flat || d.abs() <= 1e-9 {
        return Ok(vec![]);
    }
    type Row = (i64, V2, V2, f64, f64, f64, bool, bool);
    let rows: Vec<Row> = {
        let mut st = db.prepare_cached(
            "SELECT id, ax, ay, bx, by, COALESCE(bulge, 0), base_offset, height, \
             top_profile IS NOT NULL AND top_roof IS NULL AND top_auto = 0, \
             top_profile IS NOT NULL FROM wall \
             WHERE level = ?1 AND ABS(base_offset - ?2) <= ?3 AND NOT EXISTS \
             (SELECT 1 FROM wall_attach a WHERE a.wall = wall.id AND a.side = ?4) ORDER BY id",
        )?;
        let v = st
            .query_map(params![level, was, NEAR, WallSide::Base.key()], |r| {
                Ok((
                    r.get(0)?,
                    v2(r.get(1)?, r.get(2)?),
                    v2(r.get(3)?, r.get(4)?),
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        v
    };
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let rings = crate::slabs::rings(db, slab)?;
    let mut out = vec![];
    for (wall, a, b, bulge, base, height, drawn, profiled) in rows {
        if busy.contains(&wall) {
            continue;
        }
        let pts = samples(a, b, bulge, &rings);
        let on = pts.iter().filter(|&&p| on_floor(p, &rings)).count();
        if on < pts.len() {
            // a wall that only touches the outline does not stand on the floor
            let mids = pts.iter().take(pts.len().saturating_sub(2));
            if mids.into_iter().any(|&p| on_floor(p, &rings)) {
                note.partial.push(wall);
            }
            continue;
        }
        let height = height - d;
        let mut sills = vec![];
        let mut fits = height > NEAR && !drawn;
        let mut st = db.prepare_cached("SELECT id, sill, height FROM opening WHERE wall=?1")?;
        let mut q = st.query([wall])?;
        while let Some(r) = q.next()? {
            let (id, sill, h): (i64, f64, f64) = (r.get(0)?, r.get(1)?, r.get(2)?);
            // a door on the floor goes with it, a sill keeps its height
            let new = if sill <= NEAR { sill } else { sill - d };
            fits &= new >= -1e-6 && (profiled || new + h <= height + 1e-6);
            if new != sill {
                sills.push((id, new));
            }
        }
        if fits {
            note.moved.push(wall);
            out.push(WallMove { wall, base: base + d, height, sills });
        } else {
            note.kept.push(wall);
        }
    }
    Ok(out)
}

impl Model {
    /// What followed floors and walls since the last call.
    pub fn take_floor_follow(&mut self) -> FloorFollow {
        std::mem::take(&mut self.floor_follow)
    }

    /// Edges of an existing slab that the link command would tie to walls.
    pub fn slab_edges_on_walls(&self, slab: i64) -> Result<Vec<EdgeLink>, Error> {
        let level: Option<i64> = self
            .db
            .query_row("SELECT level FROM slab WHERE id=?1", [slab], |r| r.get(0))
            .optional()?;
        let Some(level) = level else {
            return Ok(vec![]);
        };
        let sk = match self.sketch_of(SketchHost::Slab(slab))? {
            Some(sk) => sk,
            None => sketch_from_rings(&self.db, slab)?,
        };
        let linked = self.boundary_links(SketchHost::Slab(slab))?;
        let skip = linked.iter().map(|l| l.link.edge).collect();
        matching_links(&self.db, level, &sk, &skip)
    }

    /// Ties those edges to their walls: one undo step, returns how many.
    pub fn link_slab_to_walls(&mut self, slab: i64) -> Result<usize, Error> {
        let links = self.slab_edges_on_walls(slab)?;
        if links.is_empty() {
            return Err(Error::Invalid("no edge of this slab lies on a wall".into()));
        }
        let sk = match self.sketch_of(SketchHost::Slab(slab))? {
            Some(sk) => sk,
            None => sketch_from_rings(&self.db, slab)?,
        };
        self.op("slab_sketch", |db| {
            let inv = crate::boundary_link::add_auto(db, Inv::default(), slab, &sk, &links)?;
            Ok((links.len(), slab, inv))
        })
    }
}
