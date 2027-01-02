// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Roofs (schema 13): from an outline with a slope per edge (hip, gable, shed, mansard) or by
//! extruding a profile; layers are a slab type (thickness along the slope normal).
//! `roof_qty` is derived: the true area and volume of each layer (area × thickness); a lining
//! stops at the wall cores that stand in it (`lining`).
//! A wall top is attached to the roof underside (`wall.top_roof`): the top profile is recomputed
//! in the same operation as the roof edit or the attachment.

use std::collections::HashMap;

use ddc_geom::mesh::Mesh;
use ddc_geom::roof::{Extrusion, Footprint, Roof, RoofQty};
use ddc_geom::shape_edit::cut_roof;
use ddc_geom::{v2, V2};
use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, Issue, Model};

#[derive(Clone, Debug, PartialEq)]
pub enum RoofKind {
    /// Outline along the bearing lines; slope of edge i (vertex i -> i+1) in degrees, None is a gable;
    /// mansard: (break height above the bearing, upper slope in degrees; None is a flat deck).
    Footprint {
        ring: Vec<(f64, f64)>,
        slopes: Vec<Option<f64>>,
        mansard: Option<(f64, Option<f64>)>,
    },
    /// Profile (u, z) over segment a→b, extruded to the left by depth.
    Extrusion {
        a: (f64, f64),
        b: (f64, f64),
        profile: Vec<(f64, f64)>,
        depth: f64,
    },
    /// A flat slope by a slope arrow over the outline: from `tail` to `head` rising by `rise`;
    /// edges carry no slope, and ends above the eave are gables.
    Arrow {
        ring: Vec<(f64, f64)>,
        tail: (f64, f64),
        head: (f64, f64),
        rise: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoofSpec {
    pub level: i64,
    /// Slab type: roof layers from top to bottom.
    pub slab_type: i64,
    /// Elevation of the roof planes above the bearing line (for an extrusion, above the profile zero).
    pub offset: f64,
    pub overhang: f64,
    /// Fascia board height (quantity only).
    pub fascia: f64,
    pub kind: RoofKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoofQuantities {
    pub geom: RoofQty,
    /// (material, thickness, area, volume) per layer from top to bottom.
    pub layers: Vec<(String, f64, f64, f64)>,
    pub thickness: f64,
    pub fascia_area: f64,
}

/// Largest overhang of one edge, m.
pub const EAVE_MAX: f64 = 5.0;

fn invalid<T>(m: String) -> Result<T, Error> {
    Err(Error::Invalid(m))
}

/// Total thickness of the roof layers.
pub(crate) fn layer_sum(db: &Connection, stype: i64) -> Result<f64, Error> {
    Ok(layers(db, stype)?.iter().map(|l| l.1).sum())
}

fn layers(db: &Connection, stype: i64) -> Result<Vec<(String, f64)>, Error> {
    let mut st =
        db.prepare("SELECT material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos")?;
    let r = st.query_map([stype], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(r.collect::<Result<_, _>>()?)
}

pub(crate) fn load(db: &Connection, id: i64) -> Result<RoofSpec, Error> {
    type Head = (
        i64,
        i64,
        String,
        [f64; 3],
        Option<f64>,
        Option<f64>,
        [Option<f64>; 5],
    );
    let h: Head = db
        .query_row(
            "SELECT level, stype, kind, offset, overhang, fascia, mansard_h, mansard_deg, ax, ay, bx, by, depth \
             FROM roof WHERE id=?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    [r.get(3)?, r.get(4)?, r.get(5)?],
                    r.get(6)?,
                    r.get(7)?,
                    [r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?],
                ))
            },
        )
        .map_err(|_| Error::Invalid(format!("no such roof {id}")))?;
    let mut st = db.prepare("SELECT x, y, slope FROM roof_vertex WHERE roof=?1 ORDER BY idx")?;
    let vs: Vec<(f64, f64, Option<f64>)> = st
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let kind = if h.2 == "arrow" {
        let e = h.6.map(|v| v.unwrap_or(0.0));
        RoofKind::Arrow {
            ring: vs.iter().map(|v| (v.0, v.1)).collect(),
            tail: (e[0], e[1]),
            head: (e[2], e[3]),
            rise: e[4],
        }
    } else if h.2 == "extrusion" {
        let e = h.6.map(|v| v.unwrap_or(0.0));
        RoofKind::Extrusion {
            a: (e[0], e[1]),
            b: (e[2], e[3]),
            profile: vs.iter().map(|v| (v.0, v.1)).collect(),
            depth: e[4],
        }
    } else {
        RoofKind::Footprint {
            ring: vs.iter().map(|v| (v.0, v.1)).collect(),
            slopes: vs.iter().map(|v| v.2).collect(),
            mansard: h.4.map(|hb| (hb, h.5)),
        }
    };
    Ok(RoofSpec {
        level: h.0,
        slab_type: h.1,
        offset: h.3[0],
        overhang: h.3[1],
        fascia: h.3[2],
        kind,
    })
}

/// Geometry of stored roof `id`: a footprint edge may have an overhang of its own.
pub(crate) fn geometry_of(db: &Connection, id: i64, s: &RoofSpec) -> Result<Roof, Error> {
    let RoofKind::Footprint { ring, slopes, mansard } = &s.kind else { return geometry(db, s) };
    let eaves = edge_overhangs(db, id)?;
    if eaves.iter().all(Option::is_none) {
        return geometry(db, s);
    }
    let elev: f64 = db
        .query_row("SELECT elevation FROM level WHERE id=?1", [s.level], |r| r.get(0))
        .map_err(|_| Error::Invalid(format!("roof: no level {}", s.level)))?;
    Footprint {
        ring: ring.iter().map(|p| v2(p.0, p.1)).collect(),
        slopes: slopes.clone(),
        base_z: elev + s.offset,
        overhang: s.overhang,
        mansard: *mansard,
    }
    .build_eaves(&eaves)
    .map_err(|e| Error::Geom(format!("roof: {}", e.explain())))
}

/// Overhang of each edge of its own (None: the roof's), in ring order.
pub(crate) fn edge_overhangs(db: &Connection, id: i64) -> Result<Vec<Option<f64>>, Error> {
    let mut st = db.prepare_cached("SELECT overhang FROM roof_vertex WHERE roof=?1 ORDER BY idx")?;
    let v = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

fn check_eaves(id: i64, eaves: &[Option<f64>], edges: usize) -> Result<(), Error> {
    if eaves.len() != edges {
        return invalid(format!("roof {id}: {} overhangs for {edges} edges", eaves.len()));
    }
    if let Some(i) = eaves.iter().position(|o| o.is_some_and(|o| !(o.is_finite() && (0.0..=EAVE_MAX).contains(&o)))) {
        return invalid(format!("roof {id}: overhang of edge {} must be from 0 to {EAVE_MAX} m", i + 1));
    }
    Ok(())
}

fn write_eaves(db: &Connection, id: i64, eaves: &[Option<f64>]) -> Result<(), Error> {
    for (i, o) in eaves.iter().enumerate() {
        db.execute("UPDATE roof_vertex SET overhang=?1 WHERE roof=?2 AND idx=?3", params![o, id, i as i64])?;
    }
    Ok(())
}

/// Old files: roof_vertex gets the per-edge overhang.
pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    let n: i64 = db.query_row(
        "SELECT count(*) FROM pragma_table_info('roof_vertex') WHERE name='overhang'",
        [],
        |r| r.get(0),
    )?;
    if n == 0 {
        db.execute_batch("ALTER TABLE roof_vertex ADD COLUMN overhang REAL")?;
    }
    Ok(())
}

pub(crate) fn geometry(db: &Connection, s: &RoofSpec) -> Result<Roof, Error> {
    let elev: f64 = db
        .query_row("SELECT elevation FROM level WHERE id=?1", [s.level], |r| {
            r.get(0)
        })
        .map_err(|_| Error::Invalid(format!("roof: no level {}", s.level)))?;
    let g = |e: ddc_geom::roof::RoofError| match e {
        ddc_geom::roof::RoofError::BadSlope { edge } => Error::Geom(format!(
            "roof: the slope of edge {edge} must be above 0 and below 89 degrees; leave the slope out for a flat edge"
        )),
        e => Error::Geom(format!("roof: {}", e.explain())),
    };
    match &s.kind {
        RoofKind::Footprint {
            ring,
            slopes,
            mansard,
        } => Footprint {
            ring: ring.iter().map(|p| v2(p.0, p.1)).collect(),
            slopes: slopes.clone(),
            base_z: elev + s.offset,
            overhang: s.overhang,
            mansard: *mansard,
        }
        .build()
        .map_err(g),
        RoofKind::Extrusion {
            a,
            b,
            profile,
            depth,
        } => Extrusion {
            a: v2(a.0, a.1),
            b: v2(b.0, b.1),
            profile: profile.clone(),
            depth: *depth,
        }
        .build(elev + s.offset)
        .map_err(g),
        RoofKind::Arrow {
            ring,
            tail,
            head,
            rise,
        } => {
            let pl = ddc_geom::slope::Plane::arrow(v2(tail.0, tail.1), v2(head.0, head.1), *rise)
                .ok_or_else(|| Error::Invalid("roof: degenerate slope arrow".into()))?;
            let r: Vec<_> = ring.iter().map(|p| v2(p.0, p.1)).collect();
            if r.len() < 3 || ddc_geom::poly::area(&r).abs() < 1e-9 {
                return Err(Error::Invalid("roof: arrow ring".into()));
            }
            Ok(ddc_geom::shape_edit::arrow_roof(&r, &pl, elev + s.offset))
        }
    }
}

pub(crate) fn check(db: &Connection, s: &RoofSpec) -> Result<Roof, Error> {
    let ls = layers(db, s.slab_type)?;
    if ls.is_empty() {
        return invalid(format!("roof: slab type {} has no layers", s.slab_type));
    }
    if ![s.offset, s.overhang, s.fascia]
        .iter()
        .all(|v| v.is_finite())
        || s.overhang < 0.0
        || s.fascia < 0.0
    {
        return invalid("roof: offset/overhang/fascia".into());
    }
    geometry(db, s)
}

/// Shaft `pieces` spanning (z0, z1) reach the roof body above them: from the underside (thickness
/// `t` off the top plane) to the top at the shaft's corners. A shaft ending below a pitched roof
/// in the attic leaves it whole.
pub(crate) fn shaft_hits(g: &Roof, pieces: &[Vec<ddc_geom::V2>], t: f64, z0: f64, z1: f64) -> bool {
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for p in pieces.iter().flatten() {
        if let (Some(top), Some(under)) = (g.top_at(*p), g.underside_at(*p, t)) {
            lo = lo.min(under);
            hi = hi.max(top);
        }
    }
    lo <= hi && z1 > lo + 1e-9 && z0 < hi - 1e-9
}

/// A roof with cutouts: sketch openings and shafts that reach it in height.
pub(crate) fn cut_geometry(db: &Connection, id: i64, s: &RoofSpec) -> Result<Roof, Error> {
    with_shafts(db, open_geometry(db, id, s)?, s)
}

/// [`cut_geometry`] with the plain openings closed, dormers and shafts stay cut; `None` without plain openings.
pub(crate) fn closed_geometry(db: &Connection, id: i64, s: &RoofSpec) -> Result<Option<Roof>, Error> {
    if crate::cuts::openings_of(db, "roof", id)?.iter().all(|o| o.dormer) {
        return Ok(None);
    }
    with_shafts(db, sketch_cuts(db, id, s, true)?, s).map(Some)
}

fn with_shafts(db: &Connection, g: Roof, s: &RoofSpec) -> Result<Roof, Error> {
    let t: f64 = layers(db, s.slab_type)?.iter().map(|l| l.1).sum();
    let mut out = g.clone();
    for (_, pieces, z0, z1) in crate::shafts::shaft_pieces(db)? {
        if shaft_hits(&g, &pieces, t, z0, z1) {
            for p in &pieces {
                out = cut_roof(&out, p, false);
            }
        }
    }
    Ok(out)
}

/// A roof with sketch openings (no shafts): an opening cuts slopes and landings, a dormer cuts slopes.
pub(crate) fn open_geometry(db: &Connection, id: i64, s: &RoofSpec) -> Result<Roof, Error> {
    sketch_cuts(db, id, s, false)
}

fn sketch_cuts(db: &Connection, id: i64, s: &RoofSpec, only_dormers: bool) -> Result<Roof, Error> {
    let mut g = crate::roof_edge::cut(db, id, s)?;
    for o in crate::cuts::openings_of(db, "roof", id)?.into_iter().filter(|o| o.dormer || !only_dormers) {
        let ring: Vec<ddc_geom::V2> = o.ring.iter().map(|p| v2(p.0, p.1)).collect();
        for p in ddc_geom::poly::convex_pieces(&ring) {
            g = cut_roof(&g, &p, o.dormer);
        }
    }
    Ok(g)
}

pub(crate) fn write(db: &Connection, s: &RoofSpec, id: Option<i64>) -> Result<i64, Error> {
    let (kind, mh, md, e) = match &s.kind {
        RoofKind::Footprint { mansard, .. } => (
            "footprint",
            mansard.map(|m| m.0),
            mansard.and_then(|m| m.1),
            [None; 5],
        ),
        RoofKind::Extrusion { a, b, depth, .. } => (
            "extrusion",
            None,
            None,
            [Some(a.0), Some(a.1), Some(b.0), Some(b.1), Some(*depth)],
        ),
        RoofKind::Arrow {
            tail, head, rise, ..
        } => (
            "arrow",
            None,
            None,
            [
                Some(tail.0),
                Some(tail.1),
                Some(head.0),
                Some(head.1),
                Some(*rise),
            ],
        ),
    };
    db.execute(
        "INSERT OR REPLACE INTO roof(id,level,stype,kind,offset,overhang,fascia,mansard_h,mansard_deg,ax,ay,bx,by,depth) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        params![id, s.level, s.slab_type, kind, s.offset, s.overhang, s.fascia, mh, md, e[0], e[1], e[2], e[3], e[4]],
    )?;
    let id = db.last_insert_rowid();
    // the edges keep their own overhangs while their count stays
    let eaves = edge_overhangs(db, id)?;
    db.execute("DELETE FROM roof_vertex WHERE roof=?1", [id])?;
    let rows: Vec<(f64, f64, Option<f64>)> = match &s.kind {
        RoofKind::Footprint { ring, slopes, .. } => ring
            .iter()
            .zip(slopes)
            .map(|(p, s)| (p.0, p.1, *s))
            .collect(),
        RoofKind::Extrusion { profile, .. } | RoofKind::Arrow { ring: profile, .. } => {
            profile.iter().map(|p| (p.0, p.1, None)).collect()
        }
    };
    let keep = matches!(s.kind, RoofKind::Footprint { .. }) && eaves.len() == rows.len();
    for (i, r) in rows.iter().enumerate() {
        let o = if keep { eaves[i] } else { None };
        db.execute(
            "INSERT INTO roof_vertex(roof, idx, x, y, slope, overhang) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id, i as i64, r.0, r.1, r.2, o],
        )?;
    }
    Ok(id)
}

fn ids(db: &Connection, sql: &str, arg: i64) -> Result<Vec<i64>, Error> {
    let mut st = db.prepare(sql)?;
    let r = st.query_map([arg], |r| r.get(0))?;
    Ok(r.collect::<Result<_, _>>()?)
}

/// Top profile of a straight wall along the roof underside: (u, h above the wall bottom).
fn wall_top(db: &Connection, wall: i64, roof: &Roof, t: f64) -> Result<Vec<(f64, f64)>, Error> {
    let (ax, ay, bx, by, base, bulge): (f64, f64, f64, f64, f64, f64) = db
        .query_row(
            "SELECT w.ax, w.ay, w.bx, w.by, l.elevation + w.base_offset, w.bulge FROM wall w \
             JOIN level l ON l.id = w.level WHERE w.id=?1",
            [wall],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .map_err(|_| Error::Invalid(format!("no such wall {wall}")))?;
    if bulge != 0.0 {
        return invalid(format!("wall {wall}: arc walls cannot attach to a roof"));
    }
    let p = roof.underside_along(v2(ax, ay), v2(bx, by), t);
    if p.len() < 2 {
        return invalid(format!("wall {wall} is not under the roof"));
    }
    let top: Vec<(f64, f64)> = p.iter().map(|q| (q.0, q.1 - base)).collect();
    if top.iter().any(|q| q.1 <= 0.0) {
        return invalid(format!("wall {wall}: roof underside below wall base"));
    }
    Ok(top)
}

/// The top `wall` would have attached to `roof`; an error where the roof does not reach it.
pub(crate) fn top_under(db: &Connection, wall: i64, roof: i64) -> Result<Vec<(f64, f64)>, Error> {
    let s = load(db, roof)?;
    let g = crate::roof_edge::shape(db, roof, &s)?;
    let t: f64 = layers(db, s.slab_type)?.iter().map(|l| l.1).sum();
    wall_top(db, wall, &g, t)
}

/// How far a wall reaches into its own roof by its construction, m: (roof, wall) -> depth. The top
/// follows the underside along the axis, so across the slope one face stands above it.
pub(crate) fn own_wall_depths(db: &Connection) -> Result<HashMap<(i64, i64), f64>, Error> {
    type Row = (i64, i64, V2, V2, Option<f64>, f64);
    let rows: Vec<Row> = db
        .prepare(
            "SELECT w.top_roof, w.id, w.ax, w.ay, w.bx, w.by, w.offset0, \
             (SELECT total(thickness) FROM wall_type_layer WHERE wtype=w.wtype) FROM wall w \
             WHERE w.top_roof IS NOT NULL AND w.bulge=0 ORDER BY w.top_roof, w.id",
        )?
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, v2(r.get(2)?, r.get(3)?), v2(r.get(4)?, r.get(5)?), r.get(6)?, r.get(7)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut out = HashMap::new();
    let mut last: Option<(i64, Option<(Roof, f64)>)> = None;
    for (id, wall, a, b, off0, total) in rows {
        if last.as_ref().map(|l| l.0) != Some(id) {
            // a roof that cannot be built has no body to clash with
            let built = load(db, id).and_then(|s| {
                let t: f64 = layers(db, s.slab_type)?.iter().map(|l| l.1).sum();
                Ok((crate::roof_edge::shape(db, id, &s)?, t))
            });
            last = Some((id, built.ok()));
        }
        let Some((roof, t)) = last.as_ref().and_then(|l| l.1.as_ref()) else { continue };
        let (d, l) = (b - a, (b - a).len());
        if l < 1e-9 {
            continue;
        }
        let side = v2(-d.y / l, d.x / l);
        let axis = roof.underside_along(a, b, *t);
        let right = crate::walls::wall_offset0_or_centred(off0, total);
        let mut deep = 0.0f64;
        for o in [right, right + total] {
            let face = roof.underside_along(a + side * o, b + side * o, *t);
            if axis.len() < 2 || face.len() < 2 {
                continue;
            }
            // both are piecewise linear: the largest gap is at a break of one of them
            for u in axis.iter().chain(&face).map(|p| p.0) {
                deep = deep.max(ddc_geom::top::height_at(&axis, u) - ddc_geom::top::height_at(&face, u));
            }
        }
        out.insert((id, wall), deep);
    }
    Ok(out)
}

/// Walls attached to a roof whose stored top stands above that roof's top surface: a hand-set
/// top, or one kept because the edited roof no longer gave a new one. Judged on the axis, so the
/// face of a thick wall down the slope is no finding.
pub(crate) fn rising_walls(db: &Connection) -> Result<Vec<crate::ElementWarning>, Error> {
    type Row = (i64, i64, V2, V2, f64, String);
    let rows: Vec<Row> = db
        .prepare(
            "SELECT w.top_roof, w.id, w.ax, w.ay, w.bx, w.by, l.elevation + w.base_offset, \
             w.top_profile FROM wall w JOIN level l ON l.id = w.level \
             WHERE w.top_roof IS NOT NULL AND w.top_profile IS NOT NULL AND w.bulge=0 \
             ORDER BY w.top_roof, w.id",
        )?
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, v2(r.get(2)?, r.get(3)?), v2(r.get(4)?, r.get(5)?), r.get(6)?, r.get(7)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut out = vec![];
    let mut last: Option<(i64, Option<(Roof, f64)>)> = None;
    for (id, wall, a, b, base, text) in rows {
        if last.as_ref().map(|l| l.0) != Some(id) {
            let built = load(db, id).and_then(|s| {
                let t: f64 = layers(db, s.slab_type)?.iter().map(|l| l.1).sum();
                Ok((crate::roof_edge::shape(db, id, &s)?, t))
            });
            last = Some((id, built.ok()));
        }
        let Some((roof, t)) = last.as_ref().and_then(|l| l.1.as_ref()) else { continue };
        let (Some(top), len) = (crate::walls::parse_top_profile(&text), (b - a).len()) else { continue };
        if len < 1e-9 {
            continue;
        }
        let mut us: Vec<f64> = roof.underside_along(a, b, *t).iter().chain(&top).map(|p| p.0).collect();
        us.extend([0.0, len]);
        us.retain(|u| (0.0..=len).contains(u));
        us.sort_by(f64::total_cmp);
        // inside each piece, next to its ends: a step has two values on the break itself
        let mut worst: Option<(f64, f64)> = None;
        for w in us.windows(2).filter(|w| w[1] - w[0] > 1e-6) {
            for k in [0.001, 0.5, 0.999] {
                let u = w[0] + (w[1] - w[0]) * k;
                let Some(z) = roof.surface_at(a + (b - a) * (u / len)) else { continue };
                let over = base + ddc_geom::top::height_at(&top, u) - z;
                if over > 0.01 && worst.is_none_or(|x| over > x.0) {
                    worst = Some((over, u));
                }
            }
        }
        if let Some((over, u)) = worst {
            out.push(crate::ElementWarning {
                table: "wall",
                id: wall,
                message: format!("rises {over:.2} m above roof {id} it is attached to, {u:.2} m from its start"),
            });
        }
    }
    Ok(out)
}

/// A wall, curtain wall or column: where it runs in plan and how high it stands.
struct Upright {
    table: &'static str,
    id: i64,
    a: V2,
    b: V2,
    bulge: f64,
    base: f64,
    height: f64,
    top: Option<Vec<(f64, f64)>>,
    half: f64,
}

impl Upright {
    /// Highest the top gets anywhere along the wall.
    fn peak(&self) -> f64 {
        self.base + self.top.as_ref().map_or(self.height, |t| t.iter().fold(0.0, |m, p| p.1.max(m)))
    }

    fn length(&self) -> f64 {
        let chord = (self.b - self.a).len();
        let half_angle = 2.0 * self.bulge.atan();
        if half_angle.abs() < 1e-9 { chord } else { chord * half_angle / half_angle.sin() }
    }

    /// Point of the axis and its left normal at `u` of 0..1; bulge = tan(angle / 4), positive is
    /// a counter-clockwise arc.
    fn at(&self, u: f64) -> (V2, V2) {
        let d = self.b - self.a;
        let chord = d.len();
        if chord < 1e-9 {
            return (self.a, v2(1.0, 0.0));
        }
        let left = v2(-d.y / chord, d.x / chord);
        if self.bulge.abs() < 1e-9 {
            return (self.a + d * u, left);
        }
        let centre = self.a + d * 0.5 + left * (chord * (1.0 - self.bulge * self.bulge) / (4.0 * self.bulge));
        let (sin, cos) = (4.0 * self.bulge.atan() * u).sin_cos();
        let r = self.a - centre;
        let p = v2(r.x * cos - r.y * sin, r.x * sin + r.y * cos);
        let n = p * (1.0 / p.len().max(1e-12));
        (centre + p, n)
    }
}

fn uprights(db: &Connection) -> Result<Vec<Upright>, Error> {
    let mut out = vec![];
    for (table, sql) in [
        (
            "wall",
            "SELECT w.id, w.ax, w.ay, w.bx, w.by, w.bulge, l.elevation + w.base_offset, w.height, \
             w.top_profile, coalesce((SELECT sum(thickness) FROM wall_type_layer t WHERE t.wtype = w.wtype), 0) / 2 \
             FROM wall w JOIN level l ON l.id = w.level ORDER BY w.id",
        ),
        (
            "curtain_wall",
            "SELECT w.id, w.ax, w.ay, w.bx, w.by, w.bulge, l.elevation + w.base_offset, w.height, \
             w.top_profile, 0.05 FROM curtain_wall w JOIN level l ON l.id = w.level ORDER BY w.id",
        ),
        (
            "col",
            "SELECT c.id, c.x, c.y, coalesce(c.tx, c.x), coalesce(c.ty, c.y), 0.0, l.elevation + c.base_offset, \
             coalesce(t.elevation, l.elevation) + c.top_offset - l.elevation - c.base_offset, NULL, 0.05 \
             FROM col c JOIN level l ON l.id = c.level LEFT JOIN level t ON t.id = c.top_level ORDER BY c.id",
        ),
    ] {
        let mut st = db.prepare(sql)?;
        let rows = st.query_map([], |r| {
            let text: Option<String> = r.get(8)?;
            Ok(Upright {
                table,
                id: r.get(0)?,
                a: v2(r.get(1)?, r.get(2)?),
                b: v2(r.get(3)?, r.get(4)?),
                bulge: r.get(5)?,
                base: r.get(6)?,
                height: r.get(7)?,
                top: text.as_deref().and_then(crate::walls::parse_top_profile),
                half: r.get(9)?,
            })
        })?;
        for row in rows {
            out.push(row?);
        }
    }
    Ok(out)
}

/// A roof whose body has a gap: its volume, an export and cuts in it cannot be trusted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenRoof {
    /// A corner of the gap in plan, m.
    pub x: f64,
    pub y: f64,
}

impl OpenRoof {
    /// None: the body is closed.
    pub fn of(body: &Mesh) -> Option<Self> {
        match ddc_geom::csg::Body::from_mesh(body, 0).check_closed(ddc_geom::Tol::default()) {
            Err(ddc_geom::csg::BodyError::OpenEdge(p, _)) => Some(Self { x: p.x, y: p.y }),
            _ => None,
        }
    }

    pub fn parse(message: &str) -> Option<Self> {
        let (x, y) = message.strip_prefix("roof body is not closed near ")?.split_once(" m:")?.0.split_once(", ")?;
        Some(Self { x: x.parse().ok()?, y: y.parse().ok()? })
    }
}

impl std::fmt::Display for OpenRoof {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "roof body is not closed near {:.3}, {:.3} m: its volume and its export can be wrong; change a slope or a size a little", self.x, self.y)
    }
}

pub(crate) fn open_bodies(db: &Connection) -> Result<Vec<crate::ElementWarning>, Error> {
    // process-wide: the check of a large model opens a copy of it each time
    static GAPS: std::sync::LazyLock<Gaps> = std::sync::LazyLock::new(Gaps::default);
    GAPS.open_bodies(db)
}

/// A shaft as it cuts roofs: (id, convex pieces, bottom, top).
type Shaft = (i64, Vec<Vec<V2>>, f64, f64);

/// What the body of a roof with known inputs showed.
struct Known {
    /// Plan box of the roof before shafts; None: not built.
    span: Option<[f64; 4]>,
    /// The shafts within `span`.
    shafts: String,
    gap: Option<OpenRoof>,
    pass: u64,
}

/// Gaps of roof bodies by what the bodies are made of: a roof is built again only after a change of its own.
#[derive(Default)]
struct Gaps {
    /// Number of the last pass, results by [`body_inputs`].
    kept: std::sync::Mutex<(u64, HashMap<String, Known>)>,
    built: std::sync::atomic::AtomicUsize,
}

impl Gaps {
    /// More results than this are thinned to those of the last pass.
    const MANY: usize = 2000;

    fn open_bodies(&self, db: &Connection) -> Result<Vec<crate::ElementWarning>, Error> {
        let ids: Vec<i64> = db.prepare("SELECT id FROM roof ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        if ids.is_empty() {
            return Ok(vec![]);
        }
        // no roof can be built with an unreadable shaft; the other warnings still come
        let Ok(shafts) = crate::shafts::shaft_pieces(db) else { return Ok(vec![]) };
        let pass = {
            let mut k = self.kept();
            k.0 += 1;
            k.0
        };
        let mut out = vec![];
        for id in ids {
            if let Some(gap) = self.gap(db, id, &shafts, pass) {
                out.push(crate::ElementWarning { table: "roof", id, message: gap.to_string() });
            }
        }
        let mut k = self.kept();
        if k.1.len() > Self::MANY {
            k.1.retain(|_, v| v.pass >= pass);
        }
        Ok(out)
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, (u64, HashMap<String, Known>)> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn gap(&self, db: &Connection, id: i64, shafts: &[Shaft], pass: u64) -> Option<OpenRoof> {
        let s = load(db, id).ok()?;
        let key = body_inputs(db, id, &s).ok()?;
        if let Some(k) = self.kept().1.get_mut(&key) {
            if k.shafts == shafts_within(shafts, k.span) {
                k.pass = pass;
                return k.gap;
            }
        }
        self.built.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let whole = open_geometry(db, id, &s).ok();
        let span = whole.as_ref().map(|g| {
            g.faces.iter().flat_map(|f| &f.pts).fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
                [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
            })
        });
        let gap = whole.and_then(|g| OpenRoof::of(&body_of(db, id, &s, g).ok()?));
        self.kept().1.insert(key, Known { span, shafts: shafts_within(shafts, span), gap, pass });
        gap
    }
}

/// All of `shafts` without a `span`.
fn shafts_within(shafts: &[Shaft], span: Option<[f64; 4]>) -> String {
    const NEAR: f64 = 0.01;
    let over = |p: &Vec<V2>| {
        span.is_none_or(|[x0, y0, x1, y1]| {
            let side = |low: f64, high: f64, at: fn(&V2) -> f64| {
                p.iter().any(|v| at(v) >= low - NEAR) && p.iter().any(|v| at(v) <= high + NEAR)
            };
            side(x0, x1, |v| v.x) && side(y0, y1, |v| v.y)
        })
    };
    let near: Vec<_> = shafts.iter().filter(|s| s.1.iter().any(over)).map(|s| (&s.1, s.2, s.3)).collect();
    if near.is_empty() { String::new() } else { format!("{near:?}") }
}

/// Everything [`mesh_db`] reads for the body of roof `id`, except the shafts.
fn body_inputs(db: &Connection, id: i64, s: &RoofSpec) -> Result<String, Error> {
    let openings: Vec<_> = crate::cuts::openings_of(db, "roof", id)?.into_iter().map(|o| (o.dormer, o.ring)).collect();
    Ok(format!(
        "{} {openings:?} {:?} {:?} {:?}",
        crate::roof_edge::cut_inputs(db, id, s)?,
        layer_sum(db, s.slab_type)?,
        crate::layer_core::roof_structure_depth(db, s.slab_type)?,
        crate::lining::stored(db, id),
    ))
}

/// Walls, curtain walls and columns that start below a roof and end above it, attached or not.
/// The whole width has to be inside the roof's outline: a parapet or a taller facade standing on
/// the edge of a roof passes it by.
pub(crate) fn through_roofs(db: &Connection, told: &[crate::ElementWarning]) -> Result<Vec<crate::ElementWarning>, Error> {
    let roofs: Vec<i64> =
        db.prepare("SELECT id FROM roof ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    if roofs.is_empty() {
        return Ok(vec![]);
    }
    // id, shape, thickness, the plan box of its faces and their heights
    let built: Vec<(i64, Roof, f64, V2, V2, f64, f64)> = roofs
        .into_iter()
        .filter_map(|id| {
            let s = load(db, id).ok()?;
            let t: f64 = layers(db, s.slab_type).ok()?.iter().map(|l| l.1).sum();
            // with its openings and shafts: what stands in a hole does not stand through
            let roof = cut_geometry(db, id, &s).ok()?;
            let (mut lo, mut hi) = (v2(f64::MAX, f64::MAX), v2(f64::MIN, f64::MIN));
            let (mut low, mut high) = (f64::MAX, f64::MIN);
            for q in roof.faces.iter().flat_map(|f| &f.pts) {
                (lo, hi) = (v2(lo.x.min(q.x), lo.y.min(q.y)), v2(hi.x.max(q.x), hi.y.max(q.y)));
                (low, high) = (low.min(q.z), high.max(q.z));
            }
            Some((id, roof, t, lo, hi, low, high))
        })
        .collect();
    let mut out = vec![];
    for e in uprights(db)? {
        if told.iter().any(|w| w.table == e.table && w.id == e.id) {
            continue;
        }
        // a vertical column has no length: it is one point
        let len = e.length();
        let steps = if len < 1e-6 { 0 } else { (len / 0.25).ceil().clamp(2.0, 400.0) as usize };
        let margin = e.half + 0.05;
        // (height above the roof, roof, distance from the start)
        let mut worst: Option<(f64, i64, f64)> = None;
        // an arc stays within its own length of either end
        let reach = if e.bulge == 0.0 { 0.0 } else { len };
        // by height first: the storeys below a roof are not walked point by point
        let peak = e.peak();
        let near: Vec<_> = built
            .iter()
            .filter(|r| {
                peak > r.5 + 0.04
                    && e.base <= r.6 + r.2
                    && e.a.x.min(e.b.x) - reach <= r.4.x
                    && e.a.x.max(e.b.x) + reach >= r.3.x
                    && e.a.y.min(e.b.y) - reach <= r.4.y
                    && e.a.y.max(e.b.y) + reach >= r.3.y
            })
            .collect();
        if near.is_empty() {
            continue;
        }
        for i in 0..=steps {
            let u = if steps == 0 { 0.0 } else { i as f64 / steps as f64 };
            let (p, n) = e.at(u);
            let top = e.base
                + e.top.as_ref().map_or(e.height, |t| ddc_geom::top::height_at(t, u * len));
            let along = v2(n.y, -n.x);
            for (id, roof, t, ..) in near.iter().copied() {
                let Some(z) = roof.surface_at(p) else { continue };
                if top - z <= 0.05 || worst.is_some_and(|w| top - z <= w.0) {
                    continue;
                }
                // asked last: the underside costs far more, and a wall trimmed to its roof never gets here
                let Some(under) = roof.underside_at(p, *t) else { continue };
                if e.base > under - 0.05 {
                    continue;
                }
                // the ends too: at the corner of a hole both sides of one wall lie on its edge
                let steps_out = [-margin, 0.0, margin];
                let covered = |across: f64| steps_out.iter().all(|u| roof.surface_at(p + n * across + along * *u).is_some());
                if steps_out.iter().all(|across| covered(*across)) {
                    worst = Some((top - z, *id, u * len));
                }
            }
        }
        if let Some((over, roof, u)) = worst {
            let at = if e.table == "col" { String::new() } else { format!(", {u:.2} m from its start") };
            out.push(crate::ElementWarning {
                table: e.table,
                id: e.id,
                message: format!("stands through roof {roof}, {over:.2} m above it{at}; trim it to the roof, or cut an opening if it is meant to pass"),
            });
        }
    }
    Ok(out)
}

/// Box of roof `id` from the underside of its eaves to its ridge.
pub(crate) fn bounds(db: &Connection, id: i64) -> Option<[f64; 6]> {
    let s = load(db, id).ok()?;
    let t: f64 = layers(db, s.slab_type).ok()?.iter().map(|l| l.1).sum();
    let roof = crate::roof_edge::shape(db, id, &s).ok()?;
    let mut b = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
    for p in roof.faces.iter().flat_map(|f| &f.pts) {
        // the eave point itself can fall just outside the faces
        let under = roof.underside_at(v2(p.x, p.y), t).unwrap_or(p.z - 1.5 * t).min(p.z - t);
        b = [b[0].min(p.x), b[1].min(p.y), b[2].min(under), b[3].max(p.x), b[4].max(p.y), b[5].max(p.z)];
    }
    (b[0] <= b[3]).then_some(b)
}

/// Recomputes the profiles of walls attached to roof `id` (with snapshots for undo).
pub(crate) fn reattach(db: &Connection, id: i64, mut inv: Inv) -> Result<Inv, Error> {
    let walls = ids(db, "SELECT id FROM wall WHERE top_roof=?1 AND top_auto<>1 ORDER BY id", id)?;
    if walls.is_empty() {
        return Ok(inv);
    }
    let s = load(db, id)?;
    let roof = crate::roof_edge::shape(db, id, &s)?;
    let t: f64 = layers(db, s.slab_type)?.iter().map(|l| l.1).sum();
    for w in walls {
        let top = wall_top(db, w, &roof, t)?;
        inv = inv.restore(db, "wall", "id", w)?;
        db.execute(
            "UPDATE wall SET top_profile=?2 WHERE id=?1",
            params![w, crate::top_profile_text(&top)],
        )?;
    }
    Ok(inv)
}

/// Like [`reattach`], but a wall whose profile cannot be built from the new shape keeps its old
/// one; for roofs joined to the edited one (editing the target is not blocked by other walls).
pub(crate) fn reattach_soft(db: &Connection, id: i64, inv: Inv) -> Result<Inv, Error> {
    let walls = ids(db, "SELECT id FROM wall WHERE top_roof=?1 AND top_auto<>1 ORDER BY id", id)?;
    reattach_walls(db, &walls, inv)
}

/// Those of `walls` that are attached by hand take their tops from their roofs again; one its
/// roof does not reach keeps the top it had.
pub(crate) fn reattach_walls(db: &Connection, walls: &[i64], mut inv: Inv) -> Result<Inv, Error> {
    let mut shapes: HashMap<i64, Option<(Roof, f64)>> = HashMap::new();
    for &w in walls {
        let roof: Option<i64> = db
            .prepare_cached("SELECT top_roof FROM wall WHERE id=?1 AND top_roof IS NOT NULL AND top_auto<>1")?
            .query_row([w], |r| r.get(0))
            .optional()?;
        let Some(id) = roof else { continue };
        let shape = shapes.entry(id).or_insert_with(|| {
            let s = load(db, id).ok()?;
            let t: f64 = layers(db, s.slab_type).ok()?.iter().map(|l| l.1).sum();
            Some((crate::roof_edge::shape(db, id, &s).ok()?, t))
        });
        let Some((roof, t)) = shape else { continue };
        let Ok(top) = wall_top(db, w, roof, *t) else { continue };
        inv = inv.restore(db, "wall", "id", w)?;
        db.execute(
            "UPDATE wall SET top_profile=?2 WHERE id=?1",
            params![w, crate::top_profile_text(&top)],
        )?;
    }
    Ok(inv)
}

/// `pieces`: the wall footprints of a level.
pub(crate) fn regenerate<'a>(db: &Connection, pieces: impl Fn(i64) -> Option<&'a crate::walls::Pieces>) -> Result<(), Error> {
    db.execute("DELETE FROM roof_qty", [])?;
    db.execute("DELETE FROM roof_core_qty WHERE roof NOT IN (SELECT id FROM roof)", [])?;
    let mut cores = None;
    for id in ids(db, "SELECT id FROM roof WHERE ?1=?1 ORDER BY id", 0)? {
        // a roof that cannot be built stays without quantities (shown in problems) and does not
        // block edits of other elements
        let Ok(s) = load(db, id) else { continue };
        let Ok(g) = cut_geometry(db, id, &s).or_else(|_| geometry_of(db, id, &s)) else {
            continue;
        };
        let q = g.quantities();
        let ls = layers(db, s.slab_type)?;
        let thick: Vec<f64> = ls.iter().map(|l| l.1).collect();
        let volumes = g.layer_volumes(&thick);
        let total: f64 = thick.iter().sum();
        let structure = crate::layer_core::roof_structure_depth(db, s.slab_type)?;
        // the walls under the roofs are read once, for the first roof with a layer they can stand in
        if structure <= total - 1e-9 && cores.is_none() {
            cores = Some(crate::lining::cores(db)?);
        }
        let holes = match &cores {
            Some(c) if structure <= total - 1e-9 && !c.is_empty() => {
                let full = geometry_of(db, id, &s).unwrap_or_else(|_| g.clone());
                crate::lining::holes(db, id, &full, (structure, total), c, &pieces)?
            }
            _ => vec![],
        };
        let taken = crate::lining::taken(&g, &holes);
        crate::lining::store(db, id, &holes)?;
        let mut above = 0.0;
        for (pos, ((mat, t), v)) in ls.into_iter().zip(volumes).enumerate() {
            // a layer below the structure loses what the wall cores stand in
            let cut = if above > structure - 1e-9 { taken } else { 0.0 };
            above += t;
            db.execute(
                "INSERT INTO roof_qty VALUES (?1,?2,?3,?4,?5)",
                params![id, pos as i64, mat, q.area - cut, v - cut * t],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn issues(db: &Connection) -> Result<Vec<Issue>, Error> {
    let mut out = vec![];
    for id in ids(
        db,
        "SELECT id FROM roof WHERE id NOT IN (SELECT roof FROM roof_qty) AND ?1=?1 ORDER BY id",
        0,
    )? {
        out.push(Issue {
            table: "roof".into(),
            id,
            problem: "roof without quantities".into(),
        });
    }
    Ok(out)
}

impl Model {
    pub fn add_roof(&mut self, s: &RoofSpec) -> Result<i64, Error> {
        check(&self.db, s)?;
        self.op("roof_add", |db| {
            let id = write(db, s, None)?;
            let inv = Inv::default()
                .delete("roof_vertex", "roof", id)
                .delete("roof", "id", id);
            let inv = crate::roof_auto::sync_roof(db, inv, id)?;
            Ok((id, id, inv))
        })
    }

    /// New roof shape/parameters; attached walls are recomputed in the same operation.
    pub fn update_roof(&mut self, id: i64, s: &RoofSpec) -> Result<(), Error> {
        self.update_roof_eaves(id, s, None)
    }

    /// `update_roof` of a footprint roof with the overhang of each new edge (None: the roof's);
    /// without `eaves` the edges keep theirs by number while their count stays.
    pub fn update_roof_eaves(
        &mut self,
        id: i64,
        s: &RoofSpec,
        eaves: Option<&[Option<f64>]>,
    ) -> Result<(), Error> {
        check(&self.db, s)?;
        if let Some(e) = eaves {
            let edges = match &s.kind {
                RoofKind::Footprint { ring, .. } => ring.len(),
                _ => return invalid(format!("roof {id}: only a footprint roof has an overhang per edge")),
            };
            check_eaves(id, e, edges)?;
        }
        // what is joined to the devices on the roof follows them
        let hung = self.hung_on(crate::Target::Roof(id))?;
        self.keep_joined("roof_edit", &hung, |m| m.op("roof_edit", |db| {
            let inv = Inv::default()
                .delete("roof_vertex", "roof", id)
                .restore(db, "roof", "id", id)?
                .restore(db, "roof_vertex", "roof", id)?;
            if db.query_row("SELECT count(*) FROM roof WHERE id=?1", [id], |r| {
                r.get::<_, i64>(0)
            })? == 0
            {
                return invalid(format!("no such roof {id}"));
            }
            let old = load(db, id)?;
            let inv = if old.level == s.level { inv } else { inv.restore(db, "comp", "host_roof", id)? };
            write(db, s, Some(id))?;
            if let Some(e) = eaves {
                write_eaves(db, id, e)?;
                geometry_of(db, id, s)?;
            }
            crate::roof_host::follow_level(db, id)?;
            let inv = crate::roof_edge::follow_roof(db, inv, id, &old, s)?;
            let inv = reattach(db, id, inv)?;
            let inv = crate::roof_edge::reattach_dependents(db, inv, id)?;
            let inv = crate::roof_auto::sync_roof(db, inv, id)?;
            Ok(((), id, inv))
        }))
    }

    /// The overhang of each edge of a footprint roof; None: the roof's own `overhang`.
    pub fn roof_edge_overhangs(&self, id: i64) -> Result<Vec<Option<f64>>, Error> {
        match load(&self.db, id)?.kind {
            RoofKind::Footprint { .. } => edge_overhangs(&self.db, id),
            _ => invalid(format!("roof {id}: only a footprint roof has an overhang per edge")),
        }
    }

    /// Sets the overhang of each edge (None: the roof's); one operation, attached walls follow.
    pub fn set_roof_edge_overhangs(&mut self, id: i64, eaves: &[Option<f64>]) -> Result<(), Error> {
        let have = self.roof_edge_overhangs(id)?;
        check_eaves(id, eaves, have.len())?;
        let s = load(&self.db, id)?;
        self.op("roof_edit", |db| {
            let inv = Inv::default()
                .delete("roof_vertex", "roof", id)
                .restore(db, "roof_vertex", "roof", id)?;
            write_eaves(db, id, eaves)?;
            geometry_of(db, id, &s)?;
            let inv = reattach(db, id, inv)?;
            let inv = crate::roof_edge::reattach_dependents(db, inv, id)?;
            let inv = crate::roof_auto::sync_roof(db, inv, id)?;
            Ok(((), id, inv))
        })
    }

    /// Roof deletion: attached walls keep their top profile and the attachment is removed.
    pub fn delete_roof(&mut self, id: i64) -> Result<(), Error> {
        self.op("roof_delete", |db| {
            let mut inv = Inv::default().restore(db, "roof", "id", id)?.restore(
                db,
                "roof_vertex",
                "roof",
                id,
            )?;
            for w in ids(db, "SELECT id FROM wall WHERE top_roof=?1", id)? {
                inv = inv.restore(db, "wall", "id", w)?;
            }
            if db.execute("DELETE FROM roof WHERE id=?1", [id])? == 0 {
                return invalid(format!("no such roof {id}"));
            }
            db.execute("DELETE FROM roof_vertex WHERE roof=?1", [id])?;
            db.execute("UPDATE wall SET top_roof=NULL WHERE top_roof=?1", [id])?;
            let inv = crate::components::drop_hosted(db, inv, "host_roof", id)?;
            let inv = crate::roof_edge::drop_roof(db, inv, id)?;
            let inv = crate::sketch::drop_owned(db, inv, "roof", id)?;
            let inv = crate::roof_auto::sync(db, inv, None)?;
            Ok(((), id, inv))
        })
    }

    pub fn roof(&self, id: i64) -> Result<RoofSpec, Error> {
        load(&self.db, id)
    }

    /// Plan pieces of the shafts that cut this roof.
    pub fn roof_shaft_rings(&self, id: i64) -> Result<Vec<Vec<(f64, f64)>>, Error> {
        let s = load(&self.db, id)?;
        let g = open_geometry(&self.db, id, &s)?;
        let t: f64 = layers(&self.db, s.slab_type)?.iter().map(|l| l.1).sum();
        Ok(crate::shafts::shaft_pieces(&self.db)?
            .into_iter()
            .filter(|(_, pieces, z0, z1)| shaft_hits(&g, pieces, t, *z0, *z1))
            .flat_map(|(_, pieces, ..)| pieces)
            .map(|p| p.iter().map(|v| (v.x, v.y)).collect())
            .collect())
    }

    /// Roof geometry with cutouts (openings, dormers, shafts).
    pub fn roof_geometry(&self, id: i64) -> Result<Roof, Error> {
        cut_geometry(&self.db, id, &load(&self.db, id)?)
    }

    /// Roof solid of full layer thickness.
    pub fn roof_mesh(&self, id: i64) -> Result<Mesh, Error> {
        mesh_db(&self.db, id)
    }

    pub fn roof_quantities(&self, id: i64) -> Result<RoofQuantities, Error> {
        let s = load(&self.db, id)?;
        let g = cut_geometry(&self.db, id, &s)?.quantities();
        let mut st = self.db.prepare(
            "SELECT q.material, l.thickness, q.area, q.volume FROM roof_qty q JOIN roof r ON r.id = q.roof \
             JOIN slab_type_layer l ON l.stype = r.stype AND l.pos = q.pos WHERE q.roof=?1 ORDER BY q.pos",
        )?;
        let ls: Vec<(String, f64, f64, f64)> = st
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?;
        Ok(RoofQuantities {
            thickness: ls.iter().map(|l| l.1).sum(),
            // the fascia profile already counts its own area
            fascia_area: if crate::roof_edge::has_fascia_sweep(&self.db, id)? {
                0.0
            } else {
                g.eave * s.fascia
            },
            geom: g,
            layers: ls,
        })
    }

    /// Attaches the top of a straight wall to the roof underside: the top profile follows the roof underside.
    pub fn attach_wall_top(&mut self, wall: i64, roof: i64) -> Result<(), Error> {
        crate::wall_spline::refuse_piece(&self.db, wall)?;
        self.op("wall_attach", |db| {
            let s = load(db, roof)?;
            let g = crate::roof_edge::shape(db, roof, &s)?;
            let t: f64 = layers(db, s.slab_type)?.iter().map(|l| l.1).sum();
            let top = wall_top(db, wall, &g, t)?;
            // the top attaches to one target only: a roof displaces a slab and a level
            let inv = Inv::default()
                .restore(db, "wall", "id", wall)?
                .sql(
                    "DELETE FROM wall_attach WHERE wall=?1 AND side='top'",
                    vec![wall.into()],
                )
                .restore(db, "wall_attach", "wall", wall)?
                .restore(db, "wall_attach_level", "wall", wall)?;
            db.execute(
                "DELETE FROM wall_attach WHERE wall=?1 AND side='top'",
                [wall],
            )?;
            db.execute("DELETE FROM wall_attach_level WHERE wall=?1", [wall])?;
            db.execute(
                "UPDATE wall SET top_profile=?2, top_roof=?3, top_auto=0, top_core=NULL WHERE id=?1",
                params![wall, crate::top_profile_text(&top), roof],
            )?;
            Ok(((), wall, inv))
        })
    }

    /// The walls whose tops follow `roof`, set from the roof in one operation: each listed wall
    /// attaches to its underside (a top the rule set becomes a hand one), every other wall on it
    /// now detaches. A refusal leaves the model as it was.
    pub fn set_roof_walls(&mut self, roof: i64, walls: &[i64]) -> Result<(), Error> {
        load(&self.db, roof)?;
        let head = |m: &Model| -> Result<i64, Error> {
            Ok(m.db.query_row("SELECT COALESCE(MAX(seq),0) FROM op", [], |r| r.get(0))?)
        };
        let before = head(self)?;
        match self.roof_walls_in(roof, walls) {
            Ok(()) => {
                self.group_guard.merged(before);
                crate::ops::merge_ops(&mut self.db, "roof_walls", before)
            }
            Err(e) => {
                while head(self)? > before {
                    self.undo()?;
                }
                Err(e)
            }
        }
    }

    fn roof_walls_in(&mut self, roof: i64, walls: &[i64]) -> Result<(), Error> {
        let now: Vec<(i64, i64)> = {
            let mut st = self.db.prepare("SELECT id, top_auto FROM wall WHERE top_roof=?1 ORDER BY id")?;
            let v = st.query_map([roof], |r| Ok((r.get(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0))))?.collect::<Result<_, _>>()?;
            v
        };
        for &(w, _) in &now {
            if !walls.contains(&w) {
                self.detach_wall_top(w)?;
            }
        }
        for &w in walls {
            if !now.iter().any(|&(n, auto)| n == w && auto != 1) {
                self.attach_wall_top(w, roof)?;
            }
        }
        Ok(())
    }

    /// Removes the attachment: the top is flat again at `height`.
    pub fn detach_wall_top(&mut self, wall: i64) -> Result<(), Error> {
        self.op("wall_detach", |db| {
            let inv = Inv::default().restore(db, "wall", "id", wall)?;
            if db.execute(
                "UPDATE wall SET top_profile=NULL, top_roof=NULL, top_auto=2, top_core=NULL WHERE id=?1",
                [wall],
            )? == 0
            {
                return invalid(format!("no such wall {wall}"));
            }
            Ok(((), wall, inv))
        })
    }

    /// Top of the wall core under the roof with finish below the load-bearing layer; None means same as the wall top.
    pub fn wall_top_core(&self, wall: i64) -> Result<Option<Vec<(f64, f64)>>, Error> {
        let t: Option<String> = self.db.query_row("SELECT top_core FROM wall WHERE id=?1", [wall], |r| r.get(0))?;
        Ok(t.as_deref().and_then(crate::walls::parse_top_profile))
    }

    /// Wall type layers treated as the core (by flag or by the load-bearing layer rule).
    pub fn wall_core_layers(&self, wtype: i64) -> Result<Vec<bool>, Error> {
        crate::layer_core::wall_core(&self.db, wtype)
    }

    pub fn wall_top_roof(&self, wall: i64) -> Result<Option<i64>, Error> {
        Ok(self
            .db
            .query_row("SELECT top_roof FROM wall WHERE id=?1", [wall], |r| {
                r.get(0)
            })?)
    }
}

/// Roof solid of full layer thickness (for geometry joining).
pub(crate) fn mesh_db(db: &Connection, id: i64) -> Result<Mesh, Error> {
    let s = load(db, id)?;
    let g = open_geometry(db, id, &s)?;
    body_of(db, id, &s, g)
}

/// Body of roof `id` from its geometry before shafts. What it reads belongs into [`body_inputs`] too.
fn body_of(db: &Connection, id: i64, s: &RoofSpec, g: Roof) -> Result<Mesh, Error> {
    let structure = crate::layer_core::roof_structure_depth(db, s.slab_type)?;
    crate::lining::body(db, id, with_shafts(db, g, s)?, (structure, layer_sum(db, s.slab_type)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerSpec, WallSpec};

    #[test]
    fn a_roof_body_with_a_gap_is_named_and_a_closed_one_is_not() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let slab_type = m.add_slab_type("R", &[LayerSpec { material: "Tiles".into(), thickness: 0.1 }]).unwrap();
        let ring = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
        let kind = RoofKind::Footprint { ring, slopes: [18.43, 18.4349, 18.43, 18.43].map(Some).to_vec(), mansard: None };
        let id = m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
        let mut body = m.roof_mesh(id).unwrap();
        assert_eq!(OpenRoof::of(&body), None);
        assert!(m.cut_warnings().unwrap().iter().all(|w| OpenRoof::parse(&w.message).is_none()));
        body.triangles.pop();
        let gap = OpenRoof::of(&body).unwrap();
        assert!((0.0..=8.0).contains(&gap.x) && (0.0..=6.0).contains(&gap.y), "{gap}");
        let told = OpenRoof::parse(&gap.to_string()).unwrap();
        assert!((told.x - gap.x).abs() < 1e-3 && (told.y - gap.y).abs() < 1e-3);
    }

    /// A hipped roof with its south-west corner at (`x`, 0) on a level of its own.
    fn hipped(m: &mut Model, x: f64) -> i64 {
        let level = m.add_level(&format!("L{x}"), 0.0).unwrap();
        let layers = [LayerSpec { material: "Concrete".into(), thickness: 0.05 }, LayerSpec { material: "Timber".into(), thickness: 0.15 }];
        let slab_type = m.add_slab_type(&format!("R{x}"), &layers).unwrap();
        let ring = vec![(x, 0.0), (x + 9.0, 0.0), (x + 9.0, 7.0), (x, 7.0)];
        let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
        m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap()
    }

    fn pit(x: f64, y: f64) -> Vec<(f64, f64)> {
        vec![(x, y), (x + 1.0, y), (x + 1.0, y + 1.0), (x, y + 1.0)]
    }

    #[test]
    fn a_roof_body_is_built_once_for_the_warnings_until_its_own_inputs_change() {
        let mut m = Model::open(":memory:").unwrap();
        let (a, b) = (hipped(&mut m, 0.0), hipped(&mut m, 40.0));
        let (bottom, top) = (m.add_level("Bottom", -3.0).unwrap(), m.add_level("Top", 12.0).unwrap());
        let gaps = Gaps::default();
        let builds = |m: &Model| {
            let n = gaps.built.load(std::sync::atomic::Ordering::Relaxed);
            assert!(gaps.open_bodies(&m.db).unwrap().is_empty());
            gaps.built.load(std::sync::atomic::Ordering::Relaxed) - n
        };
        assert_eq!(builds(&m), 2, "each roof once");
        assert_eq!(builds(&m), 0, "nothing changed");

        // edits elsewhere
        let wtype = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let (a0, b0) = ((20.0, 20.0), (25.0, 20.0));
        m.add_wall(&WallSpec { a: a0, b: b0, level: bottom, base_offset: 0.0, height: 3.0, wall_type: wtype, offset0: None }).unwrap();
        let shaft = |ring| crate::ShaftSpec { level: bottom, top_level: top, base_offset: 0.0, top_offset: 0.0, ring };
        m.add_shaft(&shaft(pit(20.0, 3.0))).unwrap();
        assert_eq!(builds(&m), 0, "a wall and a shaft beside the roofs");

        m.add_shaft(&shaft(pit(2.0, 3.0))).unwrap();
        assert_eq!(builds(&m), 1, "a shaft through one roof");
        m.undo().unwrap();
        m.add_skylight(&crate::SkylightSpec { roof: a, center: (4.5, 1.5), width: 0.8, length: 0.8, curb: 0.1 }).unwrap();
        assert_eq!(builds(&m), 1, "a skylight");
        let mut s = m.roof(b).unwrap();
        s.offset = 3.5;
        m.update_roof(b, &s).unwrap();
        assert_eq!(builds(&m), 1, "the other roof raised");
        m.undo().unwrap();
        assert_eq!(builds(&m), 0, "undo: this state is known");
    }

    /// Every row the body is made of counts as an input.
    #[test]
    fn an_unreadable_shaft_leaves_the_other_warnings_alone() {
        let mut m = Model::open(":memory:").unwrap();
        hipped(&mut m, 0.0);
        let (low, top) = (m.add_level("S0", 0.0).unwrap(), m.add_level("S1", 9.0).unwrap());
        m.db.execute("INSERT INTO shaft(id, level, top_level, base_offset, top_offset) VALUES (1, ?1, ?2, 0, 0)", [low, top]).unwrap();
        m.db.execute("INSERT INTO shaft_vertex(shaft, idx, x, y) VALUES (1, 0, 'x', 0)", []).unwrap();
        assert!(crate::shafts::shaft_pieces(&m.db).is_err());
        assert!(Gaps::default().open_bodies(&m.db).unwrap().is_empty());
    }

    #[test]
    fn a_change_of_any_input_builds_the_roof_body_again() {
        let mut m = Model::open(":memory:").unwrap();
        let id = hipped(&mut m, 0.0);
        m.add_skylight(&crate::SkylightSpec { roof: id, center: (4.5, 1.5), width: 0.8, length: 0.8, curb: 0.1 }).unwrap();
        let p: Vec<V2> = pit(6.0, 5.0).iter().map(|p| v2(p.0, p.1)).collect();
        let curves = (0..4).map(|i| ddc_geom::sketch::SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
        m.add_host_opening(crate::OpeningHost::Roof(id), &ddc_geom::sketch::Sketch { curves }, true).unwrap();
        let gaps = Gaps::default();
        gaps.open_bodies(&m.db).unwrap();
        for (k, sql) in [
            "UPDATE roof SET offset=3.1",
            "UPDATE roof SET overhang=0.5",
            "UPDATE roof SET mansard_h=1.0",
            "UPDATE roof_vertex SET slope=31 WHERE idx=0",
            "UPDATE roof_vertex SET slope=NULL WHERE idx=1",
            "UPDATE roof_vertex SET x=-0.5 WHERE idx=0",
            "UPDATE roof_vertex SET overhang=0.9 WHERE idx=2",
            "UPDATE level SET elevation=0.5",
            "UPDATE slab_type_layer SET thickness=0.06 WHERE pos=0",
            "UPDATE slab_type_layer SET material='Mineral wool' WHERE pos=1",
            "UPDATE skylight SET width=0.9",
            "UPDATE host_opening SET dormer=0",
            "INSERT OR REPLACE INTO roof_core_qty(roof, holes) SELECT id, '3 5;3.2 5;3.2 5.2;3 5.2' FROM roof",
        ]
        .into_iter()
        .enumerate()
        {
            m.sql().execute_batch(sql).unwrap();
            gaps.open_bodies(&m.db).unwrap();
            assert_eq!(gaps.built.load(std::sync::atomic::Ordering::Relaxed), k + 2, "{sql}");
        }
    }

    /// The ridge at 4.1 runs on in the line of the gable from (4.7, 4.1) to (8, 4.1).
    #[test]
    fn a_ridge_in_the_line_of_a_gable_leaves_a_closed_body() {
        for turn in 0..12 {
            let (sin, cos) = (turn as f64 * 0.37).sin_cos();
            let mut m = Model::open(":memory:").unwrap();
            let level = m.add_level("L0", 0.0).unwrap();
            let slab_type = m.add_slab_type("R", &[LayerSpec { material: "Tiles".into(), thickness: 0.1 }]).unwrap();
            let ring = [(0.0, 0.0), (8.0, 0.0), (8.0, 4.1), (4.7, 4.1), (4.7, 8.2), (0.0, 8.2)];
            let ring = ring.map(|p: (f64, f64)| (cos * p.0 - sin * p.1, sin * p.0 + cos * p.1)).to_vec();
            let slopes = vec![Some(14.0), Some(55.0), None, None, Some(14.0), Some(19.0)];
            let kind = RoofKind::Footprint { ring, slopes, mansard: None };
            let id = m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
            assert_eq!(OpenRoof::of(&m.roof_mesh(id).unwrap()), None, "turn {turn}");
        }
    }

    fn wall_vol(m: &Model, w: i64) -> f64 {
        m.sql()
            .query_row("SELECT sum(volume) FROM wall_qty WHERE wall=?1", [w], |r| {
                r.get(0)
            })
            .unwrap()
    }

    fn near(a: f64, b: f64, what: &str) {
        assert!((a - b).abs() < 1e-9, "{what}: {a} vs {b}");
    }

    fn setup() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L0", 0.0).unwrap();
        let st = m
            .add_slab_type(
                "Roof",
                &[
                    LayerSpec {
                        material: "Tiles".into(),
                        thickness: 0.05,
                    },
                    LayerSpec {
                        material: "Rafters".into(),
                        thickness: 0.15,
                    },
                ],
            )
            .unwrap();
        (m, l, st)
    }

    fn rect() -> Vec<(f64, f64)> {
        vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)]
    }

    /// A section through the hip end: the hips run from the cut up to the ridge behind it, and a
    /// view too shallow for the whole ridge shows it as far as it reaches.
    #[test]
    fn a_section_shows_the_hips_between_the_cut_and_the_ridge() {
        let (mut m, l, st) = setup();
        let kind = RoofKind::Footprint { ring: rect(), slopes: vec![Some(30.0); 4], mansard: None };
        let id = m.add_roof(&RoofSpec { level: l, slab_type: st, offset: 3.0, overhang: 0.0, fascia: 0.2, kind }).unwrap();
        let top = m.roof_mesh(id).unwrap().positions.iter().fold(f64::MIN, |z, p| z.max(p.z));
        // across the 10 m length, 1.5 m in from the hip end and looking along the ridge
        let edges = |depth: f64| -> Vec<((f64, f64), (f64, f64))> {
            let s = crate::SectionSpec { kind: crate::ViewKind::Section, name: "A".into(), a: (1.5, 8.0), b: (1.5, -2.0), depth, far_clip: true, steps: vec![] };
            let v = m.section_view(&s, &[]).unwrap();
            let e = |p: &crate::ViewPrim| match p {
                crate::ViewPrim::Edge { table: "roof", a, b, .. } => Some((*a, *b)),
                _ => None,
            };
            v.prims.iter().filter_map(e).collect()
        };
        for depth in [12.0, 4.0] {
            let v = edges(depth);
            let at_top = |p: (f64, f64)| (p.1 - top).abs() < 1e-6;
            let slanted = v.iter().filter(|(a, b)| at_top(*a) != at_top(*b) && (a.0 - b.0).abs() > 0.5).count();
            assert!(slanted >= 2, "depth {depth}: no hips up to the ridge in {v:?}");
        }
    }

    #[test]
    fn hip_roof_quantities_layers_and_undo() {
        let (mut m, l, st) = setup();
        let s = RoofSpec {
            level: l,
            slab_type: st,
            offset: 3.0,
            overhang: 0.0,
            fascia: 0.2,
            kind: RoofKind::Footprint {
                ring: rect(),
                slopes: vec![Some(30.0); 4],
                mansard: None,
            },
        };
        let id = m.add_roof(&s).unwrap();
        let q = m.roof_quantities(id).unwrap();
        let a = 60.0 / 30f64.to_radians().cos();
        near(q.geom.area, a, "area");
        near(q.geom.ridge, 4.0, "ridge");
        near(q.layers[0].3, a * 0.05, "tiles");
        near(q.layers[1].3, a * 0.15, "rafters");
        near(q.fascia_area, 32.0 * 0.2, "fascia");
        assert!(m.roof_mesh(id).unwrap().is_watertight());
        assert_eq!(m.roof(id).unwrap(), s);
        m.assert_integrity();
        let mut g = s.clone();
        g.kind = RoofKind::Footprint {
            ring: rect(),
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: None,
        };
        m.update_roof(id, &g).unwrap();
        near(
            m.roof_quantities(id).unwrap().geom.ridge,
            10.0,
            "gable ridge",
        );
        m.undo().unwrap();
        assert_eq!(m.roof(id).unwrap(), s);
        assert!(m.delete_slab_type(st).is_err());
        m.delete_roof(id).unwrap();
        m.assert_integrity();
        m.undo().unwrap();
        m.assert_integrity();
        let bad = RoofSpec {
            kind: RoofKind::Footprint {
                ring: rect(),
                slopes: vec![None; 4],
                mansard: None,
            },
            ..s
        };
        assert!(m.add_roof(&bad).is_err());
    }

    /// A slope of 0 is not a flat edge: it is refused with a message that says what to do.
    #[test]
    fn a_zero_slope_is_refused_in_words() {
        let (mut m, l, st) = setup();
        let s = RoofSpec {
            level: l,
            slab_type: st,
            offset: 3.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: RoofKind::Footprint {
                ring: rect(),
                slopes: vec![Some(0.0); 4],
                mansard: None,
            },
        };
        let e = m.add_roof(&s).unwrap_err().to_string();
        assert!(e.contains("degrees") && e.contains("flat"), "{e}");
        assert!(!e.contains("BadSlope"), "{e}");
    }

    /// The level and the offset are in the geometry once: its heights, the drawn body and the
    /// wall trimmed under it are all absolute.
    #[test]
    fn a_roof_on_a_raised_level_has_absolute_heights() {
        let (mut m, _, st) = setup();
        let l = m.add_level("Up", 6.0).unwrap();
        let spec = RoofSpec {
            level: l,
            slab_type: st,
            offset: 0.5,
            overhang: 0.0,
            fascia: 0.0,
            kind: RoofKind::Footprint { ring: rect(), slopes: vec![Some(30.0); 4], mansard: None },
        };
        let id = m.add_roof(&spec).unwrap();
        let g = m.roof_geometry(id).unwrap();
        near(g.top_at(v2(5.0, 1e-9)).unwrap(), 6.5, "eave");
        let top = 6.5 + 3.0 * 30f64.to_radians().tan();
        near(g.top_at(v2(5.0, 3.0)).unwrap(), top, "ridge");
        let hi = m.roof_mesh(id).unwrap().positions.iter().map(|p| p.z).fold(f64::MIN, f64::max);
        assert!((hi - top).abs() < 1e-5, "the drawn body reaches {hi}, the ridge is at {top}");
    }

    #[test]
    fn gable_wall_attaches_to_roof_underside() {
        let (mut m, l, st) = setup();
        let wt = m
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "Brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let w = m
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (0.0, 6.0),
                level: l,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        let r = m
            .add_roof(&RoofSpec {
                level: l,
                slab_type: st,
                offset: 3.0,
                overhang: 0.0,
                fascia: 0.0,
                kind: RoofKind::Footprint {
                    ring: rect(),
                    slopes: vec![Some(45.0), None, Some(45.0), None],
                    mansard: None,
                },
            })
            .unwrap();
        m.attach_wall_top(w, r).unwrap();
        let dz = 0.2 * 2f64.sqrt();
        let top = m.wall_top_profile(w).unwrap().unwrap();
        assert_eq!(top.len(), 3);
        near(top[0].1, 3.0 - dz, "eave");
        near(top[1].0, 3.0, "ridge u");
        near(top[1].1, 6.0 - dz, "ridge");
        // gable wall 6 × 0.2: a rectangle 3 − dz plus a triangle 6 × 3 / 2
        let v: f64 = wall_vol(&m, w);
        let plan = 6.0 * 0.2; // centred axis, ends without joints
        assert!((v - plan * (3.0 - dz + 1.5)).abs() < 0.2 * 0.2 * 3.0, "{v}");
        assert_eq!(m.wall_top_roof(w).unwrap(), Some(r));
        // a roof edit (30° slope) recomputes the wall in the same operation
        let mut s = m.roof(r).unwrap();
        s.kind = RoofKind::Footprint {
            ring: rect(),
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: None,
        };
        m.update_roof(r, &s).unwrap();
        let t30 = 30f64.to_radians().tan();
        let top = m.wall_top_profile(w).unwrap().unwrap();
        near(
            top[1].1,
            3.0 + 3.0 * t30 - 0.2 / 30f64.to_radians().cos(),
            "ridge 30",
        );
        m.undo().unwrap();
        near(
            m.wall_top_profile(w).unwrap().unwrap()[1].1,
            6.0 - dz,
            "undo restores wall",
        );
        m.delete_roof(r).unwrap();
        assert_eq!(m.wall_top_roof(w).unwrap(), None);
        m.assert_integrity();
        m.undo().unwrap();
        assert_eq!(m.wall_top_roof(w).unwrap(), Some(r));
        m.detach_wall_top(w).unwrap();
        assert_eq!(m.wall_top_profile(w).unwrap(), None);
        m.assert_integrity();
    }

    /// Gable of 45 degrees, eaves at 3.0 along y = 0 and y = 6, 0.2 m thick: over the axis at y the
    /// underside is at 3.0 + y - 0.2 x sqrt 2. The wall is 6.0 x 0.2 m.
    #[test]
    fn a_wall_moved_under_its_roof_stays_attached() {
        let (mut m, l, st) = setup();
        let layer = LayerSpec { material: "Brick".into(), thickness: 0.2 };
        let wt = m.add_wall_type("W", &[layer]).unwrap();
        let (a, b) = ((2.0, 1.0), (8.0, 1.0));
        let spec = WallSpec { a, b, level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let w = m.add_wall(&spec).unwrap();
        let kind = RoofKind::Footprint { ring: rect(), slopes: vec![Some(45.0), None, Some(45.0), None], mansard: None };
        let r = m.add_roof(&RoofSpec { level: l, slab_type: st, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
        m.attach_wall_top(w, r).unwrap();
        let stands = |m: &Model, y: f64, what: &str| {
            let h = 3.0 + y - 0.2 * 2f64.sqrt();
            let top = m.wall_top_profile(w).unwrap().unwrap();
            assert!(top.iter().all(|p| (p.1 - h).abs() < 1e-6), "{what}: {top:?}, not {h}");
            assert!((wall_vol(m, w) - 6.0 * 0.2 * h).abs() < 1e-6, "{what}: {}", wall_vol(m, w));
            assert_eq!(m.wall_top_roof(w).unwrap(), Some(r), "{what}");
        };
        stands(&m, 1.0, "attached");
        let (wall, roof) = (crate::Target::Wall(w), crate::Target::Roof(r));
        m.move_elements(&[wall], (0.0, 1.0)).unwrap();
        stands(&m, 2.0, "wall moved up the slope");
        m.undo().unwrap();
        stands(&m, 1.0, "undo");
        m.move_elements(&[roof], (0.0, -1.0)).unwrap();
        stands(&m, 2.0, "roof moved");
        m.undo().unwrap();
        m.move_elements(&[wall, roof], (0.0, 5.0)).unwrap();
        stands(&m, 1.0, "both moved");
        m.undo().unwrap();
        // lifted by 0.5 m, in place or by a wall edit, the wall is that much shorter
        let lifted = |m: &Model, base: f64, h: f64, what: &str| {
            let top = m.wall_top_profile(w).unwrap().unwrap();
            assert!(top.iter().all(|p| (p.1 - h).abs() < 1e-6), "{what}: {top:?}, not {h}");
            let at: f64 = m.sql().query_row("SELECT base_offset FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
            assert!((at - base).abs() < 1e-9, "{what}: {at}");
            assert_eq!(m.wall_top_roof(w).unwrap(), Some(r), "{what}");
        };
        let h = 4.0 - 0.2 * 2f64.sqrt();
        m.lift_elements(&[wall], 0.5).unwrap();
        lifted(&m, 0.5, h - 0.5, "wall lifted");
        m.undo().unwrap();
        stands(&m, 1.0, "undo of the lift");
        let up = crate::Edit::Wall { id: w, spec: WallSpec { base_offset: 0.5, ..spec.clone() }, bulge: 0.0 };
        m.apply_edits(&[up]).unwrap();
        lifted(&m, 0.5, h - 0.5, "wall edited");
        m.undo().unwrap();
        stands(&m, 1.0, "undo of the edit");
        m.lift_elements(&[roof], 0.5).unwrap();
        lifted(&m, 0.0, h + 0.5, "roof lifted");
        m.undo().unwrap();
        m.lift_elements(&[wall, roof], 0.5).unwrap();
        lifted(&m, 0.5, h, "both lifted");
        m.undo().unwrap();
        stands(&m, 1.0, "undo of both");
        // off the roof the wall keeps the top it had
        m.move_elements(&[wall], (0.0, 20.0)).unwrap();
        stands(&m, 1.0, "moved off the roof");
        m.undo().unwrap();
        // on a floor raised by 0.5 m the wall follows with its base; its top stays under the roof
        let floor = crate::SlabSpec { level: l, slab_type: st, offset: 0.0, outer: rect(), holes: vec![] };
        let floor = m.add_slab(&floor).unwrap();
        m.apply_edits(&[crate::Edit::Slab { id: floor, level: l, slab_type: st, offset: 0.5 }]).unwrap();
        lifted(&m, 0.5, h - 0.5, "floor raised");
        m.undo().unwrap();
        lifted(&m, 0.0, h, "undo of the floor");
        m.assert_integrity();
    }

    #[test]
    fn extrusion_roof_and_migration_from_12() {
        let (mut m, l, st) = setup();
        let id = m
            .add_roof(&RoofSpec {
                level: l,
                slab_type: st,
                offset: 3.0,
                overhang: 0.0,
                fascia: 0.0,
                kind: RoofKind::Extrusion {
                    a: (0.0, 0.0),
                    b: (8.0, 0.0),
                    profile: vec![(0.0, 0.0), (4.0, 2.0), (8.0, 0.0)],
                    depth: 10.0,
                },
            })
            .unwrap();
        let q = m.roof_quantities(id).unwrap();
        near(q.geom.area, 20.0 * 20f64.sqrt(), "area");
        near(q.layers[1].3, 20.0 * 20f64.sqrt() * 0.15, "layer volume");
        // a schema 12 file (without the new tables and wall.top_roof) opens additively
        let path = std::env::temp_dir().join(format!("ddc_t79_{}.ddc", std::process::id()));
        let p = path.to_str().unwrap().to_string();
        let _ = std::fs::remove_file(&p);
        {
            let mut v = Model::open(&p).unwrap();
            v.add_level("A", 0.0).unwrap();
            v.sql()
                .execute_batch(
                    "DROP TABLE col; DROP TABLE beam; DROP TABLE member_type; DROP TABLE member_qty;
                     DROP TABLE roof; DROP TABLE roof_vertex; DROP TABLE roof_qty;
                     ALTER TABLE wall DROP COLUMN top_roof;
                     UPDATE meta SET value=12 WHERE key='schema_version';",
                )
                .unwrap();
        }
        let v = Model::open(&p).unwrap();
        assert_eq!(v.schema_version().unwrap(), crate::schema::VERSION);
        assert!(v.check_integrity().unwrap().is_empty());
        assert_eq!(v.level_list().unwrap().len(), 1);
        drop(v);
        let _ = std::fs::remove_file(&p);
    }
}
