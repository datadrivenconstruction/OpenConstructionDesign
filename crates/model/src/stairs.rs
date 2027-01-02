// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stairs and railings (schema 14). A stair is defined by bottom/top levels, shape (straight, L, U),
//! width, maximum riser and tread (or the 2R + T rule); riser count, landings, stringers, exact
//! solids and quantities come from `ddc_geom::stair`. A railing follows a stair edge, an edge of
//! another host (`edge_host`) or a sketch; `stair_qty`/`railing_qty` are derived.

use ddc_geom::section::{Prism, Zfn};
use ddc_geom::stair::{
    Railing, RailingLayout, RailingQty, Shape, Stair, StairDef, StairError, StairPlan, StairQty,
};
use ddc_geom::{v2, v3, V2};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeSet;

use crate::edge_host::{self, EdgeHost};
use crate::ops::Inv;
use crate::{Error, LineClass, Model, ViewPrim};

#[derive(Clone, Debug, PartialEq)]
pub struct StairSpec {
    pub level: i64,
    pub top_level: i64,
    pub base_offset: f64,
    pub top_offset: f64,
    pub shape: Shape,
    /// Midpoint of the bottom line of the first riser.
    pub origin: (f64, f64),
    /// Direction of ascent, rad.
    pub angle: f64,
    pub width: f64,
    pub max_riser: f64,
    pub tread: Option<f64>,
    pub landing: f64,
    pub thickness: f64,
    pub stringer: Option<(f64, f64)>,
    pub material: String,
    /// A post in the core of a spiral narrow enough for one; stairs made before it have none.
    pub post: bool,
}

impl StairSpec {
    pub fn straight(level: i64, top_level: i64, origin: (f64, f64), angle: f64) -> Self {
        StairSpec {
            level,
            top_level,
            base_offset: 0.0,
            top_offset: 0.0,
            shape: Shape::Straight,
            origin,
            angle,
            width: 1.2,
            max_riser: 0.18,
            tread: None,
            landing: 1.2,
            thickness: 0.15,
            stringer: None,
            material: "Concrete".into(),
            post: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RailingHost {
    /// Stair edge: 0 is left, 1 is right (in the direction of ascent).
    Stair { stair: i64, side: u8 },
    /// An edge of another element: the path is derived and follows the element.
    Edge(EdgeHost),
    /// Sketch: points (x, y, z relative to the level).
    Path(Vec<(f64, f64, f64)>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct RailingSpec {
    pub level: i64,
    pub host: RailingHost,
    pub height: f64,
    pub post_spacing: f64,
    pub baluster_spacing: f64,
    pub post: f64,
    pub baluster: f64,
    pub rail: (f64, f64),
    pub material: String,
}

impl RailingSpec {
    pub fn new(level: i64, host: RailingHost) -> Self {
        RailingSpec {
            level,
            host,
            height: 0.9,
            post_spacing: 1.0,
            baluster_spacing: 0.12,
            post: 0.05,
            baluster: 0.02,
            rail: (0.05, 0.04),
            material: "Steel".into(),
        }
    }
}

fn elev(db: &Connection, l: i64) -> Result<f64, Error> {
    db.query_row("SELECT elevation FROM level WHERE id=?1", [l], |r| r.get(0))
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no level {l}")))
}

fn def(db: &Connection, s: &StairSpec) -> Result<StairDef, Error> {
    let z0 = elev(db, s.level)? + s.base_offset;
    let z1 = elev(db, s.top_level)? + s.top_offset;
    Ok(StairDef {
        origin: v2(s.origin.0, s.origin.1),
        angle: s.angle,
        base_z: z0,
        height: z1 - z0,
        width: s.width,
        max_riser: s.max_riser,
        tread: s.tread,
        landing: s.landing,
        thickness: s.thickness,
        stringer: s.stringer,
        shape: s.shape,
    })
}

fn layout(db: &Connection, s: &StairSpec) -> Result<Stair, Error> {
    def(db, s)?
        .layout()
        .map(|l| Stair { post: s.post, ..l })
        .map_err(|e| Error::Invalid(format!("stair: {e}")))
}

/// The inner stringers of a U-shaped stair do not fit between its flights (metres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NarrowStringer {
    pub gap: f64,
    /// Width built; 0 when they are left out.
    pub got: f64,
    pub set: f64,
}

impl std::fmt::Display for NarrowStringer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "stringers between the flights: gap {} m, width {} m, set {} m", self.gap, self.got, self.set)
    }
}

impl NarrowStringer {
    pub fn parse(message: &str) -> Option<Self> {
        let (gap, rest) = message.strip_prefix("stringers between the flights: gap ")?.split_once(" m, width ")?;
        let (got, set) = rest.strip_suffix(" m")?.split_once(" m, set ")?;
        Some(Self { gap: gap.parse().ok()?, got: got.parse().ok()?, set: set.parse().ok()? })
    }
}

/// Why a stored stair cannot be built; `None` means it can.
fn problem(db: &Connection, id: i64) -> Option<String> {
    match layout_of(db, id).err()? {
        Error::Invalid(s) => Some(s.strip_prefix("stair: ").map_or(s.clone(), str::to_string)),
        e => Some(e.to_string()),
    }
}

/// `s` with the least change that lets it be built: a typed tread goes back to the 2R + T rule, a
/// flight left too short gets its two risers. `None` when neither helps.
fn repaired(db: &Connection, s: &StairSpec) -> Option<StairSpec> {
    let mut f = s.clone();
    for _ in 0..2 {
        let d = def(db, &f).ok()?;
        match d.layout() {
            Ok(_) => return Some(f),
            Err(StairError::Comfort { .. }) if f.tread.is_some() => f.tread = None,
            Err(StairError::Split { first, .. }) => {
                let n = match f.shape {
                    Shape::Straight => 2,
                    Shape::L { first: None, .. } | Shape::U { first: None, .. } => 4,
                    _ => first + 2,
                };
                f.max_riser = d.height / n as f64;
            }
            Err(_) => return None,
        }
    }
    layout(db, &f).is_ok().then_some(f)
}

/// The stair drawn for one that cannot be built: the repaired one, else the usual one of its shape
/// and width.
fn stand_in(db: &Connection, s: &StairSpec) -> Result<Option<Stair>, Error> {
    if let Some(l) = repaired(db, s).and_then(|f| layout(db, &f).ok()) {
        return Ok(Some(l));
    }
    let shape = match s.shape {
        Shape::L { left, .. } => Shape::L { left, first: None },
        Shape::U { left, gap, .. } => Shape::U { left, first: None, gap },
        other => other,
    };
    Ok(StairDef { height: 3.0, max_riser: 0.18, tread: None, shape, ..def(db, s)? }.layout().ok())
}

/// Whether `s` may take the place of stair `id`: it can be built, or the stair cannot be built as it
/// is and only its place, direction or width changes.
fn may_become(db: &Connection, id: i64, s: &StairSpec) -> Result<(), Error> {
    let Err(why) = layout(db, s) else { return Ok(()) };
    let old = load(db, id)?;
    let broken = layout(db, &old).is_err();
    let placed = StairSpec { origin: s.origin, angle: s.angle, width: s.width, ..old };
    let sound = [s.origin.0, s.origin.1, s.angle, s.width].iter().all(|v| v.is_finite()) && s.width > 0.0;
    if broken && sound && placed == *s { Ok(()) } else { Err(why) }
}

/// Outlines that stand for a stair that cannot be built: those of the repaired one, else of the
/// usual one of its shape and width.
fn stub_rings(db: &Connection, s: &StairSpec) -> Result<Vec<Vec<V2>>, Error> {
    let at = v2(s.origin.0, s.origin.1);
    if let Shape::Spiral { radius, .. } = s.shape {
        if radius.is_finite() && radius > 0.0 {
            let turn = |k: i32| f64::from(k) * std::f64::consts::TAU / 24.0;
            return Ok(vec![(0..24).map(|k| at + v2(turn(k).cos(), turn(k).sin()) * radius).collect()]);
        }
    }
    let rings = stand_in(db, s)?.map(|l| l.plan(0.0).outline).unwrap_or_default();
    Ok(if rings.is_empty() { ddc_geom::ramp::axis_rings(&[at], s.width) } else { rings })
}

/// Stairs that cannot be built, with what stands in for them.
pub(crate) fn unbuilt(db: &Connection) -> Result<Vec<crate::views::StandIn>, Error> {
    let mut out = vec![];
    for id in ids(db, "SELECT id FROM stair ORDER BY id")? {
        let s = load(db, id)?;
        if layout(db, &s).is_err() {
            let d = def(db, &s)?;
            out.push((id, stub_rings(db, &s)?, [d.base_z, d.base_z + d.height]));
        }
    }
    Ok(out)
}

/// Thickness of the stand-in: it lies on the base of the stair, so the floor does not hide it.
fn stub_thickness(s: &StairSpec) -> f64 {
    if s.thickness > 0.0 { s.thickness } else { 0.1 }
}

pub(crate) fn warnings(db: &Connection) -> Result<Vec<crate::ElementWarning>, Error> {
    let mut out = vec![];
    for id in ids(db, "SELECT id FROM stair ORDER BY id")? {
        let Some(why) = problem(db, id) else { continue };
        out.push(crate::ElementWarning { table: "stair", id, message: format!("stair cannot be built: {why}") });
    }
    for id in ids(db, "SELECT id FROM stair WHERE kind='u' AND stringer_w IS NOT NULL ORDER BY id")? {
        // told above
        let Ok(l) = layout_of(db, id) else { continue };
        let (Some(got), Some((set, _)), Shape::U { gap, .. }) = (l.narrow_stringer(), l.stringer, l.shape) else {
            continue;
        };
        let message = NarrowStringer { gap, got, set }.to_string();
        out.push(crate::ElementWarning { table: "stair", id, message });
    }
    Ok(out)
}

/// Layout of a stored stair.
pub(crate) fn layout_of(db: &Connection, id: i64) -> Result<Stair, Error> {
    layout(db, &load(db, id)?)
}

pub(crate) fn load(db: &Connection, id: i64) -> Result<StairSpec, Error> {
    db.query_row(
        "SELECT level,top_level,base_offset,top_offset,kind,turn,x,y,angle,width,max_riser,tread,first,\
         gap,landing,thickness,stringer_w,stringer_h,material,spiral_r,spiral_core,spiral_turn,spiral_post FROM stair WHERE id=?1",
        [id],
        |r| {
            let kind: String = r.get(4)?;
            let left = r.get::<_, i64>(5)? != 0;
            let first: Option<i64> = r.get(12)?;
            let first = first.map(|v| v as usize);
            let gap: f64 = r.get(13)?;
            let shape = match kind.as_str() {
                "l" => Shape::L { left, first },
                "u" => Shape::U { left, first, gap },
                "spiral" => Shape::Spiral {
                    radius: r.get::<_, Option<f64>>(19)?.unwrap_or(0.0),
                    core: r.get::<_, Option<f64>>(20)?.unwrap_or(0.0),
                    turn: r.get::<_, Option<f64>>(21)?.unwrap_or(0.0),
                },
                _ => Shape::Straight,
            };
            let sw: Option<f64> = r.get(16)?;
            let sh: Option<f64> = r.get(17)?;
            Ok(StairSpec {
                level: r.get(0)?,
                top_level: r.get(1)?,
                base_offset: r.get(2)?,
                top_offset: r.get(3)?,
                shape,
                origin: (r.get(6)?, r.get(7)?),
                angle: r.get(8)?,
                width: r.get(9)?,
                max_riser: r.get(10)?,
                tread: r.get(11)?,
                landing: r.get(14)?,
                thickness: r.get(15)?,
                stringer: sw.zip(sh),
                material: r.get(18)?,
                post: r.get::<_, Option<i64>>(22)?.unwrap_or(0) != 0,
            })
        },
    )
    .optional()?
    .ok_or_else(|| Error::Invalid(format!("no such stair {id}")))
}

fn write(db: &Connection, s: &StairSpec, id: Option<i64>) -> Result<i64, Error> {
    let (kind, left, first, gap, spiral) = match s.shape {
        Shape::Straight => ("straight", false, None, 0.0, None),
        Shape::L { left, first } => ("l", left, first, 0.0, None),
        Shape::U { left, first, gap } => ("u", left, first, gap, None),
        Shape::Spiral { radius, core, turn } => ("spiral", false, None, 0.0, Some((radius, core, turn))),
    };
    let (spr, spc, spt) = spiral.map_or((None, None, None), |(a, b, c)| (Some(a), Some(b), Some(c)));
    db.execute(
        "INSERT OR REPLACE INTO stair(id,level,top_level,base_offset,top_offset,kind,turn,x,y,angle,width,\
         max_riser,tread,first,gap,landing,thickness,stringer_w,stringer_h,material,spiral_r,spiral_core,spiral_turn,spiral_post,etype) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,\
         (SELECT etype FROM stair WHERE id=?1))",
        params![
            id,
            s.level,
            s.top_level,
            s.base_offset,
            s.top_offset,
            kind,
            left as i64,
            s.origin.0,
            s.origin.1,
            s.angle,
            s.width,
            s.max_riser,
            s.tread,
            first.map(|v| v as i64),
            gap,
            s.landing,
            s.thickness,
            s.stringer.map(|v| v.0),
            s.stringer.map(|v| v.1),
            crate::material_look::assign("stair", &s.material, ""),
            spr,
            spc,
            spt,
            s.post.then_some(1i64)
        ],
    )?;
    Ok(db.last_insert_rowid())
}

/// Turns a stair-hosted railing into a sketch railing at its current absolute position.
pub(crate) fn detach_railing(db: &Connection, id: i64) -> Result<(), Error> {
    let def = railing_def(db, id)?;
    let level: i64 = db.query_row("SELECT level FROM railing WHERE id=?1", [id], |r| r.get(0))?;
    let z0 = elev(db, level)?;
    db.execute("DELETE FROM railing_vertex WHERE railing=?1", [id])?;
    for (i, p) in def.path.iter().enumerate() {
        db.execute(
            "INSERT INTO railing_vertex VALUES (?1,?2,?3,?4,?5)",
            params![id, i as i64, p.x, p.y, p.z - z0],
        )?;
    }
    db.execute("UPDATE railing SET stair=NULL, side=NULL WHERE id=?1", [id])?;
    Ok(())
}

/// Stored path points (x, y, z relative to the level).
pub(crate) fn vertices(db: &Connection, id: i64) -> Result<Vec<(f64, f64, f64)>, Error> {
    let mut st = db.prepare_cached("SELECT x, y, z FROM railing_vertex WHERE railing=?1 ORDER BY idx")?;
    let r = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(r.collect::<Result<_, _>>()?)
}

pub(crate) fn write_vertices(db: &Connection, id: i64, pts: &[(f64, f64, f64)]) -> Result<(), Error> {
    db.execute("DELETE FROM railing_vertex WHERE railing=?1", [id])?;
    let mut st = db.prepare_cached("INSERT INTO railing_vertex(railing, idx, x, y, z) VALUES (?1,?2,?3,?4,?5)")?;
    for (i, p) in pts.iter().enumerate() {
        st.execute(params![id, i as i64, p.0, p.1, p.2])?;
    }
    Ok(())
}

/// Railing path in world elevations.
fn railing_def(db: &Connection, id: i64) -> Result<Railing, Error> {
    type Row = (i64, Option<i64>, Option<i64>, [f64; 7]);
    let h: Row = db
        .query_row(
            "SELECT level, stair, side, height, post_spacing, baluster_spacing, post, baluster, rail_w, rail_h \
             FROM railing WHERE id=?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    [r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?],
                ))
            },
        )
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no such railing {id}")))?;
    let path = match h.1 {
        Some(st) => {
            let s = layout(db, &load(db, st)?)?;
            let side = h.2.unwrap_or(0).clamp(0, 1) as usize;
            s.rail_paths()[side].clone()
        }
        None => {
            let z = elev(db, h.0)?;
            vertices(db, id)?.into_iter().map(|p| v3(p.0, p.1, p.2 + z)).collect()
        }
    };
    let v = h.3;
    Ok(Railing {
        path,
        height: v[0],
        post_spacing: v[1],
        baluster_spacing: v[2],
        post: v[3],
        baluster: v[4],
        rail: (v[5], v[6]),
    })
}

fn spec_railing(db: &Connection, s: &RailingSpec) -> Result<Railing, Error> {
    let path = match &s.host {
        RailingHost::Stair { stair, side } => {
            let st = layout(db, &load(db, *stair)?)?;
            st.rail_paths()[(*side).min(1) as usize].clone()
        }
        RailingHost::Edge(h) => edge_host::path_on(db, h)?,
        RailingHost::Path(p) => {
            let z = elev(db, s.level)?;
            p.iter().map(|q| v3(q.0, q.1, q.2 + z)).collect()
        }
    };
    let r = Railing {
        path,
        height: s.height,
        post_spacing: s.post_spacing,
        baluster_spacing: s.baluster_spacing,
        post: s.post,
        baluster: s.baluster,
        rail: s.rail,
    };
    r.check()
        .map_err(|e| Error::Invalid(format!("railing: {e}")))?;
    Ok(r)
}

fn write_railing(db: &Connection, s: &RailingSpec) -> Result<i64, Error> {
    write_railing_as(db, s, None)
}

fn write_railing_as(db: &Connection, s: &RailingSpec, row: Option<i64>) -> Result<i64, Error> {
    let (stair, side) = match &s.host {
        RailingHost::Stair { stair, side } => (Some(*stair), Some(*side as i64)),
        RailingHost::Path(_) | RailingHost::Edge(_) => (None, None),
    };
    let level = match &s.host {
        RailingHost::Edge(h) => edge_host::level_of(db, h)?,
        _ => s.level,
    };
    db.execute(
        // over the old row: a delete would take the element's properties and phase with it
        "INSERT OR REPLACE INTO railing(id,level,stair,side,height,post_spacing,baluster_spacing,post,baluster,rail_w,rail_h,material,etype) \
         VALUES (?12,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,(SELECT etype FROM railing WHERE id=?12))",
        params![
            level,
            stair,
            side,
            s.height,
            s.post_spacing,
            s.baluster_spacing,
            s.post,
            s.baluster,
            s.rail.0,
            s.rail.1,
            crate::material_look::assign("railing", &s.material, ""),
            row
        ],
    )?;
    let id = db.last_insert_rowid();
    match &s.host {
        RailingHost::Path(p) => write_vertices(db, id, p)?,
        RailingHost::Edge(h) => {
            let z = elev(db, level)?;
            let pts: Vec<_> = edge_host::path_on(db, h)?.iter().map(|q| (q.x, q.y, q.z - z)).collect();
            write_vertices(db, id, &pts)?;
            edge_host::write(db, id, h)?;
        }
        RailingHost::Stair { .. } => {}
    }
    Ok(id)
}

fn ids_where(db: &Connection, sql: &str, level: i64) -> Result<Vec<i64>, Error> {
    let mut st = db.prepare(sql)?;
    let r = st.query_map([level], |r| r.get(0))?;
    Ok(r.collect::<Result<_, _>>()?)
}

fn ids(db: &Connection, sql: &str) -> Result<Vec<i64>, Error> {
    let mut st = db.prepare(sql)?;
    let r = st.query_map([], |r| r.get(0))?;
    Ok(r.collect::<Result<_, _>>()?)
}

pub(crate) fn regenerate(db: &Connection) -> Result<(), Error> {
    db.execute("DELETE FROM stair_qty", [])?;
    db.execute("DELETE FROM railing_qty", [])?;
    let stairs = ids(db, "SELECT id FROM stair ORDER BY id")?;
    let rails = ids(db, "SELECT id FROM railing ORDER BY id")?;
    write_qty(db, &stairs, &rails)
}

/// Railings to take anew: on a changed stair, or with changed path points (`points` are rowids).
pub(crate) fn dirty_railings(
    db: &Connection,
    stairs: &BTreeSet<i64>,
    points: &[i64],
    out: &mut BTreeSet<i64>,
) -> Result<(), Error> {
    for &s in stairs {
        out.extend(edge_host::hosted_on(db, "stair", s)?);
    }
    let mut lost = false;
    let mut st = db.prepare_cached("SELECT railing FROM railing_vertex WHERE rowid=?1")?;
    for p in points {
        match st.query_row([p], |r| r.get(0)).optional()? {
            Some(r) => {
                out.insert(r);
            }
            None => lost = true,
        }
    }
    if lost {
        // a path whose points are all gone names no owner any more
        out.extend(ids(
            db,
            "SELECT q.railing FROM railing_qty q JOIN railing r ON r.id=q.railing \
             WHERE r.stair IS NULL AND NOT EXISTS(SELECT 1 FROM railing_vertex v WHERE v.railing=q.railing)",
        )?);
    }
    Ok(())
}

/// Quantities of these stairs and railings only.
pub(crate) fn regenerate_ids(
    db: &Connection,
    stairs: &BTreeSet<i64>,
    rails: &BTreeSet<i64>,
) -> Result<(), Error> {
    let alive = |table: &str, set: &BTreeSet<i64>| -> Result<Vec<i64>, Error> {
        let mut del = db.prepare_cached(&format!("DELETE FROM {table}_qty WHERE {table}=?1"))?;
        let mut has = db.prepare_cached(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)"))?;
        let mut out = vec![];
        for &id in set {
            del.execute([id])?;
            if has.query_row([id], |r| r.get(0))? {
                out.push(id);
            }
        }
        Ok(out)
    };
    write_qty(db, &alive("stair", stairs)?, &alive("railing", rails)?)
}

fn write_qty(db: &Connection, stairs: &[i64], rails: &[i64]) -> Result<(), Error> {
    for &id in stairs {
        let Ok(s) = layout(db, &load(db, id)?) else {
            continue;
        };
        let q = s.quantities();
        db.execute(
            "INSERT INTO stair_qty VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                id,
                q.risers as i64,
                q.treads as i64,
                q.riser,
                q.tread,
                q.run_length,
                q.volume,
                q.landing_volume,
                q.stringer_volume
            ],
        )?;
    }
    for &id in rails {
        let Ok(r) = railing_def(db, id) else { continue };
        if r.check().is_err() {
            continue;
        }
        let q = r.quantities();
        db.execute(
            "INSERT INTO railing_qty VALUES (?1,?2,?3,?4,?5)",
            params![
                id,
                q.length,
                q.posts as i64,
                q.balusters as i64,
                q.post_volume + q.baluster_volume + q.rail_volume + q.bottom_volume
            ],
        )?;
    }
    Ok(())
}

/// Stair prisms for sections: flights (top is the steps, bottom is a sloped slab) and landings.
pub(crate) fn prisms(db: &Connection) -> Result<Vec<(i64, String, Prism)>, Error> {
    let mut out = vec![];
    for id in ids(db, "SELECT id FROM stair ORDER BY id")? {
        let spec = load(db, id)?;
        let Ok(s) = layout(db, &spec) else { continue };
        for f in &s.flights {
            let zf = |prof: Vec<(f64, f64)>| Zfn {
                o: f.start,
                z: f.z0,
                grad: v2(0.0, 0.0),
                dir: f.dir,
                prof,
            };
            out.push((
                id,
                spec.material.clone(),
                Prism {
                    rings: vec![s.flight_ring(f)],
                    bottom: zf(s.flight_bottom(f)),
                    top: zf(s.flight_top(f)),
                    voids: vec![],
                },
            ));
        }
        for l in &s.landings {
            out.push((
                id,
                spec.material.clone(),
                Prism {
                    rings: vec![l.ring.clone()],
                    bottom: Zfn::flat(l.top - s.thickness),
                    top: Zfn::flat(l.top),
                    voids: vec![],
                },
            ));
        }
    }
    Ok(out)
}

/// Checked stair insert for importers (`id` = Some: replace that row in place).
pub fn put_stair(db: &Connection, s: &StairSpec, id: Option<i64>) -> Result<i64, Error> {
    layout(db, s)?;
    write(db, s, id)
}

/// Checked railing insert for importers; with `id` the old row and its vertices are replaced.
pub fn put_railing(db: &Connection, s: &RailingSpec, id: Option<i64>) -> Result<i64, Error> {
    spec_railing(db, s)?;
    if let Some(old) = id {
        // the pin triggers watch only its level once it has a host
        if crate::groups::is_pinned_in(db, "railing", old)? {
            return Err(Error::Invalid(format!("{}: railing {old}", crate::groups::PINNED_MSG)));
        }
        db.execute("DELETE FROM railing_vertex WHERE railing=?1", [old])?;
        db.execute("DELETE FROM railing_host WHERE railing=?1", [old])?;
    }
    write_railing_as(db, s, id)
}

impl Model {
    /// Stairs on `level`, by id.
    pub fn stairs(&self, level: i64) -> Result<Vec<i64>, Error> {
        ids_where(&self.db, "SELECT id FROM stair WHERE level=?1 ORDER BY id", level)
    }

    /// Railings on `level`, by id.
    pub fn railings(&self, level: i64) -> Result<Vec<i64>, Error> {
        ids_where(&self.db, "SELECT id FROM railing WHERE level=?1 ORDER BY id", level)
    }

    pub fn add_stair(&mut self, s: &StairSpec) -> Result<i64, Error> {
        layout(&self.db, s)?;
        self.op("stair_add", |db| {
            let id = write(db, s, None)?;
            Ok((id, id, Inv::default().delete("stair", "id", id)))
        })
    }

    /// A stair that cannot be built at present may still be moved, turned and widened.
    pub fn update_stair(&mut self, id: i64, s: &StairSpec) -> Result<(), Error> {
        may_become(&self.db, id, s)?;
        self.op("stair_edit", |db| {
            load(db, id)?;
            let inv = Inv::default().restore(db, "stair", "id", id)?;
            write(db, s, Some(id))?;
            Ok(((), id, inv))
        })
    }

    pub fn delete_stair(&mut self, id: i64) -> Result<(), Error> {
        self.delete_ref("stair", "stair_delete", id, &[])
    }

    pub fn stair(&self, id: i64) -> Result<StairSpec, Error> {
        load(&self.db, id)
    }

    /// Layout: risers, tread, flights, landings.
    pub fn stair_layout(&self, id: i64) -> Result<Stair, Error> {
        layout(&self.db, &load(&self.db, id)?)
    }

    /// The layout a stair of the values `s` would have, nothing written.
    pub fn stair_layout_as(&self, s: &StairSpec) -> Result<Stair, Error> {
        layout(&self.db, s)
    }

    /// The layout of `s`, or of what is drawn for it when it cannot be built.
    pub fn stair_drawn_as(&self, s: &StairSpec) -> Result<Option<Stair>, Error> {
        layout(&self.db, s).map(Some).or_else(|_| stand_in(&self.db, s))
    }

    /// Whether [`Model::update_stair`] takes `s` for stair `id`.
    pub fn stair_may_become(&self, id: i64, s: &StairSpec) -> Result<(), Error> {
        may_become(&self.db, id, s)
    }

    /// Why a stair cannot be built at present; `None` means it can.
    pub fn stair_problem(&self, id: i64) -> Result<Option<String>, Error> {
        load(&self.db, id)?;
        Ok(problem(&self.db, id))
    }

    /// A stair that cannot be built with the least change that repairs it; `None` for one that is
    /// built or that needs other levels.
    pub fn stair_repair(&self, id: i64) -> Result<Option<StairSpec>, Error> {
        let s = load(&self.db, id)?;
        Ok(repaired(&self.db, &s).filter(|f| *f != s))
    }

    /// Height between the two ends of a stair, built or not.
    pub fn stair_rise(&self, id: i64) -> Result<f64, Error> {
        Ok(def(&self.db, &load(&self.db, id)?)?.height)
    }

    /// Outlines of the stand-in of a stair that cannot be built.
    pub fn stair_stub_rings(&self, id: i64) -> Result<Vec<Vec<V2>>, Error> {
        stub_rings(&self.db, &load(&self.db, id)?)
    }

    /// 3D stand-in for the same case: flat slabs at the base. No quantity or export takes them.
    pub fn stair_stub_meshes(&self, id: i64) -> Result<Vec<ddc_geom::mesh::Mesh>, Error> {
        let s = load(&self.db, id)?;
        let t = stub_thickness(&s);
        let top = def(&self.db, &s)?.base_z + t;
        Ok(ddc_geom::ramp::flat_meshes(stub_rings(&self.db, &s)?, top, t))
    }

    pub fn stair_quantities(&self, id: i64) -> Result<StairQty, Error> {
        Ok(self.stair_layout(id)?.quantities())
    }

    pub fn stair_meshes(&self, id: i64) -> Result<Vec<ddc_geom::mesh::Mesh>, Error> {
        Ok(self.stair_layout(id)?.meshes())
    }

    /// Stair plan for cut height `cut_height` above level `level`.
    pub fn stair_plan(&self, id: i64, level: i64, cut_height: f64) -> Result<StairPlan, Error> {
        let z = elev(&self.db, level)? + cut_height;
        Ok(self.stair_layout(id)?.plan(z))
    }

    /// Railings of the level in the drawing: both sides of the handrail and the posts; a railing
    /// that stands wholly above the cut is dashed.
    pub fn railings_plan(&self, level: i64, cut_height: f64) -> Result<Vec<ViewPrim>, Error> {
        let cut = elev(&self.db, level)? + cut_height;
        let mut out = vec![];
        for id in self.railings(level)? {
            let Ok(r) = railing_def(&self.db, id) else { continue };
            if r.check().is_err() {
                continue;
            }
            let l = r.layout();
            let above = r.path.iter().all(|p| p.z > cut + 1e-9);
            let class = if above { LineClass::Overhead } else { LineClass::Projection };
            let mut e = |a: (f64, f64), b: (f64, f64)| {
                out.push(ViewPrim::Edge { table: "railing", element: id, class, a, b })
            };
            for w in l.rail.windows(2) {
                let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
                let len = dx.hypot(dy);
                if len < 1e-9 {
                    continue;
                }
                let (nx, ny) = (-dy / len * r.rail.0 / 2.0, dx / len * r.rail.0 / 2.0);
                for s in [1.0, -1.0] {
                    e((w[0].x + nx * s, w[0].y + ny * s), (w[1].x + nx * s, w[1].y + ny * s));
                }
            }
            let h = r.post / 2.0;
            for p in &l.posts {
                let c = [(p.x - h, p.y - h), (p.x + h, p.y - h), (p.x + h, p.y + h), (p.x - h, p.y + h)];
                for k in 0..4 {
                    e(c[k], c[(k + 1) % 4]);
                }
            }
        }
        Ok(out)
    }

    pub fn add_railing(&mut self, s: &RailingSpec) -> Result<i64, Error> {
        spec_railing(&self.db, s)?;
        self.op("railing_add", |db| {
            let id = write_railing(db, s)?;
            let inv = Inv::default()
                .delete("railing_vertex", "railing", id)
                .delete("railing_host", "railing", id)
                .delete("railing", "id", id);
            Ok((id, id, inv))
        })
    }

    /// Railings along both stair edges in one operation.
    pub fn add_stair_railings(&mut self, stair: i64, tpl: &RailingSpec) -> Result<[i64; 2], Error> {
        let level = load(&self.db, stair)?.level;
        self.add_two_railings([0, 1].map(|side| RailingSpec {
            level,
            host: RailingHost::Stair { stair, side },
            ..tpl.clone()
        }))
    }

    /// Railings along the left and the right edge of a stair or a ramp in one operation.
    pub fn add_side_railings(&mut self, kind: &str, id: i64, tpl: &RailingSpec) -> Result<[i64; 2], Error> {
        if kind == "stair" {
            return self.add_stair_railings(id, tpl);
        }
        let left = self.railing_edge(kind, id, 0, None)?;
        let right = self.railing_edge(kind, id, 1, None)?;
        self.add_two_railings([left, right].map(|host| RailingSpec { host, ..tpl.clone() }))
    }

    fn add_two_railings(&mut self, specs: [RailingSpec; 2]) -> Result<[i64; 2], Error> {
        for s in &specs {
            spec_railing(&self.db, s)?;
        }
        self.op("railing_add", |db| {
            let a = write_railing(db, &specs[0])?;
            let b = write_railing(db, &specs[1])?;
            let inv = [a, b].iter().fold(Inv::default(), |inv, &r| {
                inv.delete("railing_vertex", "railing", r)
                    .delete("railing_host", "railing", r)
                    .delete("railing", "id", r)
            });
            Ok(([a, b], a, inv))
        })
    }

    pub fn delete_railing(&mut self, id: i64) -> Result<(), Error> {
        self.delete_ref(
            "railing",
            "railing_delete",
            id,
            &[("railing_vertex", "railing"), ("railing_host", "railing")],
        )
    }

    /// The whole path of a sketch railing (x, y, z relative to the level): vertex editing via handles.
    pub fn set_railing_path(&mut self, id: i64, pts: &[(f64, f64, f64)]) -> Result<(), Error> {
        if pts.len() < 2 {
            return Err(Error::Invalid("railing path needs 2+ points".into()));
        }
        if let Some((k, h)) = edge_host::host_of(&self.db, id)?.filter(|h| h.0 != "stair") {
            return Err(Error::Invalid(format!(
                "railing {id} follows {k} {h}: edit the {k}, or set the railing's host to path first"
            )));
        }
        self.op("railing_path", |db| {
            let n: i64 = db.query_row(
                "SELECT count(*) FROM railing WHERE id=?1 AND stair IS NULL",
                [id],
                |r| r.get(0),
            )?;
            if n == 0 {
                return Err(Error::Invalid(format!("no sketch railing {id}")));
            }
            let inv = Inv::default()
                .delete("railing_vertex", "railing", id)
                .restore(db, "railing_vertex", "railing", id)?;
            write_vertices(db, id, pts)?;
            Ok(((), id, inv))
        })
    }

    /// Moves a railing to another host in one operation, keeping its id and its parameters: a
    /// host's edge (the railing takes the host's level), or a sketch path; an empty path keeps the
    /// railing where it stands now.
    pub fn set_railing_host(&mut self, id: i64, host: RailingHost) -> Result<(), Error> {
        let mut s = self.railing(id)?;
        s.host = match host {
            RailingHost::Path(p) if p.is_empty() => {
                let z = elev(&self.db, s.level)?;
                let now = spec_railing(&self.db, &s)?.path;
                RailingHost::Path(now.iter().map(|q| (q.x, q.y, q.z - z)).collect())
            }
            RailingHost::Stair { stair, side } => {
                s.level = load(&self.db, stair)?.level;
                RailingHost::Stair { stair, side: side.min(1) }
            }
            RailingHost::Edge(h) => {
                s.level = edge_host::level_of(&self.db, &h)?;
                RailingHost::Edge(h)
            }
            h => h,
        };
        spec_railing(&self.db, &s)?;
        self.op("railing_host", |db| {
            let inv = Inv::default()
                .delete("railing_vertex", "railing", id)
                .delete("railing_host", "railing", id)
                .restore(db, "railing", "id", id)?
                .restore(db, "railing_vertex", "railing", id)?
                .restore(db, "railing_host", "railing", id)?;
            put_railing(db, &s, Some(id))?;
            Ok(((), id, inv))
        })
    }

    /// Stored railing parameters; the path or host is reported, not derived.
    pub fn railing(&self, id: i64) -> Result<RailingSpec, Error> {
        type Row = (i64, Option<i64>, Option<i64>, [f64; 7], String);
        let h: Row = self
            .db
            .query_row(
                "SELECT level, stair, side, height, post_spacing, baluster_spacing, post, baluster, \
                 rail_w, rail_h, material FROM railing WHERE id=?1",
                [id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        [r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?],
                        r.get(10)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no such railing {id}")))?;
        let host = match h.1 {
            Some(stair) => RailingHost::Stair {
                stair,
                side: h.2.unwrap_or(0).clamp(0, 1) as u8,
            },
            None => match edge_host::load(&self.db, id)? {
                Some(h) => RailingHost::Edge(h),
                None => RailingHost::Path(self.railing_path(id)?),
            },
        };
        let v = h.3;
        Ok(RailingSpec {
            level: h.0,
            host,
            height: v[0],
            post_spacing: v[1],
            baluster_spacing: v[2],
            post: v[3],
            baluster: v[4],
            rail: (v[5], v[6]),
            material: h.4,
        })
    }

    /// Height, spacing and section sizes; level and host keep their own edits.
    pub fn update_railing(&mut self, id: i64, s: &RailingSpec) -> Result<(), Error> {
        spec_railing(&self.db, s)?;
        self.op("railing_edit", |db| {
            let inv = Inv::default().restore(db, "railing", "id", id)?;
            let n = db.execute(
                "UPDATE railing SET height=?2, post_spacing=?3, baluster_spacing=?4, post=?5, \
                 baluster=?6, rail_w=?7, rail_h=?8, material=?9 WHERE id=?1",
                params![
                    id,
                    s.height,
                    s.post_spacing,
                    s.baluster_spacing,
                    s.post,
                    s.baluster,
                    s.rail.0,
                    s.rail.1,
                    crate::material_look::assign("railing", &s.material, "")
                ],
            )?;
            if n == 0 {
                return Err(Error::Invalid(format!("no such railing {id}")));
            }
            Ok(((), id, inv))
        })
    }

    /// Path points relative to the level, also of a railing on an edge (empty: it follows a stair).
    pub fn railing_path(&self, id: i64) -> Result<Vec<(f64, f64, f64)>, Error> {
        vertices(&self.db, id)
    }

    pub fn railing_layout(&self, id: i64) -> Result<RailingLayout, Error> {
        Ok(railing_def(&self.db, id)?.layout())
    }

    pub fn railing_quantities(&self, id: i64) -> Result<RailingQty, Error> {
        Ok(railing_def(&self.db, id)?.quantities())
    }

    pub fn railing_meshes(&self, id: i64) -> Result<Vec<ddc_geom::mesh::Mesh>, Error> {
        Ok(railing_def(&self.db, id)?.meshes())
    }

    /// The railing's path and sizes, for a viewer that draws it in more detail.
    pub fn railing_geom(&self, id: i64) -> Result<Railing, Error> {
        railing_def(&self.db, id)
    }
}

/// Spiral columns `stair.spiral_r/spiral_core/spiral_turn/spiral_post` on files made before them.
pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    for (col, ty) in [("spiral_r", "REAL"), ("spiral_core", "REAL"), ("spiral_turn", "REAL"), ("spiral_post", "INTEGER")] {
        let has: i64 = db.query_row(
            "SELECT count(*) FROM pragma_table_info('stair') WHERE name=?1",
            [col],
            |r| r.get(0),
        )?;
        if has == 0 {
            db.execute_batch(&format!("ALTER TABLE stair ADD COLUMN {col} {ty};"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SectionSpec, ViewKind};

    fn model() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let a = m.add_level("L1", 0.0).unwrap();
        let b = m.add_level("L2", 3.0).unwrap();
        (m, a, b)
    }

    #[test]
    fn a_railing_is_drawn_in_the_plan_of_its_level() {
        let (mut m, l0, l1) = model();
        let id = m.add_railing(&RailingSpec::new(l0, RailingHost::Path(vec![(0.0, 0.0, 0.0), (2.0, 0.0, 0.0)]))).unwrap();
        let prims = m.railings_plan(l0, 1.2).unwrap();
        // two handrail edges and three posts of four edges
        assert_eq!(prims.len(), 2 + 3 * 4);
        assert!(prims.iter().all(|p| matches!(p, ViewPrim::Edge { table: "railing", element, class: LineClass::Projection, .. } if *element == id)));
        assert!(m.railings_plan(l1, 1.2).unwrap().is_empty());
    }

    #[test]
    fn stringers_that_do_not_fit_between_the_flights_are_told() {
        for (gap, got) in [(0.0, Some(0.0)), (0.06, Some(0.03)), (0.1, None), (0.2, None)] {
            let (mut m, l0, l1) = model();
            let s = StairSpec {
                shape: Shape::U { left: true, first: None, gap },
                stringer: Some((0.05, 0.3)),
                ..StairSpec::straight(l0, l1, (0.0, 0.0), 0.0)
            };
            let id = m.add_stair(&s).unwrap();
            let told: Vec<_> = m.cut_warnings().unwrap().into_iter().filter(|w| w.table == "stair").collect();
            let want = got.map(|got| NarrowStringer { gap, got, set: 0.05 });
            assert_eq!(told.first().and_then(|w| NarrowStringer::parse(&w.message)), want, "gap {gap}: {told:?}");
            assert_eq!(told.len(), want.is_some() as usize);
            assert!(told.iter().all(|w| w.id == id));
            let four = m.stair_layout(id).unwrap().stringers_per_flight() == 2;
            assert_eq!(four, got != Some(0.0), "gap {gap}");
        }
    }

    /// Tread 0.30 m, 17 risers: 2R + T is 0.641 m in a storey of 2.9 m and 0.66 m in one of 3.06 m.
    #[test]
    fn a_stair_its_new_storey_height_leaves_unbuilt_is_told() {
        let mut m = Model::open(":memory:").unwrap();
        let a = m.add_level("L1", 0.0).unwrap();
        let b = m.add_level("L2", 2.9).unwrap();
        let s = StairSpec { tread: Some(0.3), ..StairSpec::straight(a, b, (0.0, 0.0), 0.0) };
        let id = m.add_stair(&s).unwrap();
        let told = |m: &Model| -> Vec<(i64, String)> {
            let all = m.cut_warnings().unwrap();
            all.into_iter().filter(|w| w.table == "stair").map(|w| (w.id, w.message)).collect()
        };
        assert_eq!(told(&m), vec![]);
        m.update_level(b, "L2", 3.06).unwrap();
        let t = told(&m);
        assert_eq!((t.len(), t[0].0), (1, id));
        assert!(t[0].1.starts_with("stair cannot be built: 2 x riser + tread = 0.660 m"), "{t:?}");
        m.undo().unwrap();
        assert_eq!(told(&m), vec![]);
    }

    /// 3.06 m in 17 risers of 0.18: the rule gives a tread of 0.27, a run of 16 x 0.27 = 4.32 m and a
    /// stand-in of 4.32 x 1.2 x 0.15 = 0.7776 m3.
    #[test]
    fn a_stair_that_cannot_be_built_keeps_a_stand_in_without_quantities() {
        let mut m = Model::open(":memory:").unwrap();
        let a = m.add_level("L1", 0.0).unwrap();
        let b = m.add_level("L2", 2.9).unwrap();
        let s = StairSpec { tread: Some(0.3), ..StairSpec::straight(a, b, (0.0, 0.0), 0.0) };
        let id = m.add_stair(&s).unwrap();
        assert_eq!((m.stair_problem(id).unwrap(), m.stair_repair(id).unwrap()), (None, None));
        m.update_level(b, "L2", 3.06).unwrap();
        assert!(m.stair_problem(id).unwrap().is_some() && m.stair_meshes(id).is_err());
        let ms = m.stair_stub_meshes(id).unwrap();
        assert_eq!(ms.len(), 1);
        assert!((ms[0].volume().abs() - 0.7776).abs() < 1e-6, "{}", ms[0].volume());
        assert!(ms[0].positions.iter().all(|p| p.z > -1e-9 && p.z < 0.15 + 1e-9), "on the floor, not in it");
        let unbuilt = |v: &[ViewPrim]| v.iter().filter(|p| matches!(p, ViewPrim::Edge { table: "stair", element, class: LineClass::Unbuilt, .. } if *element == id)).count();
        for v in [m.stairs_plan(a, 1.2).unwrap(), m.stairs_arriving(b, 1.2).unwrap()] {
            assert_eq!((v.len(), unbuilt(&v)), (6, 6), "four sides and a cross");
        }
        assert_eq!(prisms(&m.db).unwrap().len(), 0, "no body");
        // across the flight: a crossed frame 1.2 m wide over the storey, no cut body; none in an elevation
        let view = |kind| {
            let s = crate::SectionSpec { kind, name: "S".into(), a: (2.0, -3.0), b: (2.0, 3.0), depth: 9.0, far_clip: true, steps: vec![] };
            let of = |p: &ViewPrim| matches!(p, ViewPrim::Edge { table: "stair", .. } | ViewPrim::SectionCut { table: "stair", .. });
            m.section_view(&s, &[]).unwrap().prims.into_iter().filter(of).collect::<Vec<_>>()
        };
        let cut = view(crate::ViewKind::Section);
        assert_eq!((cut.len(), unbuilt(&cut)), (6, 6));
        let mut b4 = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for p in &cut {
            let ViewPrim::Edge { a, b, .. } = p else { panic!("{p:?}") };
            for q in [a, b] {
                b4 = [b4[0].min(q.0), b4[1].min(q.1), b4[2].max(q.0), b4[3].max(q.1)];
            }
        }
        assert!((b4[2] - b4[0] - 1.2).abs() < 1e-6 && b4[1].abs() < 1e-9 && (b4[3] - 3.06).abs() < 1e-9, "{b4:?}");
        assert_eq!(view(crate::ViewKind::Elevation).len(), 0);
        let rows: i64 = m.db.query_row("SELECT count(*) FROM stair_qty WHERE stair=?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0);
        let fixed = m.stair_repair(id).unwrap().unwrap();
        assert_eq!(fixed, StairSpec { tread: None, ..s });
        m.update_stair(id, &fixed).unwrap();
        let l = m.stair_layout(id).unwrap();
        assert!(l.risers == 17 && (l.tread - 0.27).abs() < 1e-9, "{l:?}");
        // the upper level under the lower one: no repair, still in sight
        m.update_level(b, "L2", -1.0).unwrap();
        assert_eq!(m.stair_repair(id).unwrap(), None);
        assert_eq!(m.stair_stub_meshes(id).unwrap().len(), 1);
    }

    /// 14 risers in the first flight need 16 in all: 2.7 / 16 = 0.16875 m.
    #[test]
    fn a_flight_left_too_short_is_repaired_by_a_lower_riser() {
        let (mut m, a, b) = model();
        let shape = Shape::L { left: true, first: Some(14) };
        let id = m.add_stair(&StairSpec { shape, ..StairSpec::straight(a, b, (0.0, 0.0), 0.0) }).unwrap();
        m.update_level(b, "L2", 2.7).unwrap();
        assert_eq!(m.stair_stub_rings(id).unwrap().len(), 3, "two flights and the landing");
        let fixed = m.stair_repair(id).unwrap().unwrap();
        assert!((fixed.max_riser - 0.16875).abs() < 1e-12);
        m.update_stair(id, &fixed).unwrap();
        assert_eq!(m.stair_layout(id).unwrap().risers, 16);
    }

    /// Levels at 0, 3 and 6 m: a stair from the first to the last is seen on the one between.
    #[test]
    fn a_stair_that_passes_a_level_is_in_its_plan() {
        let (mut m, a, b) = model();
        let c = m.add_level("L3", 6.0).unwrap();
        let through = m.add_stair(&StairSpec::straight(a, c, (0.0, 0.0), 0.0)).unwrap();
        m.add_stair(&StairSpec::straight(a, b, (0.0, 10.0), 0.0)).unwrap();
        m.add_stair(&StairSpec::straight(b, c, (0.0, 20.0), 0.0)).unwrap();
        assert_eq!(m.stairs_passing(b).unwrap(), vec![through]);
        assert!(m.stairs_passing(a).unwrap().is_empty() && m.stairs_passing(c).unwrap().is_empty());
        // once: 4 sides, 34 risers, 2 lines of the cut, 1 of the arrow and 2 of its head
        let drawn = m.stairs_plan(b, 1.2).unwrap();
        let n = drawn.iter().filter(|p| matches!(p, ViewPrim::Edge { element, .. } if *element == through)).count();
        assert_eq!(n, 43);
    }

    #[test]
    fn stair_3000_has_17_risers_of_176_47() {
        let (mut m, a, b) = model();
        let id = m
            .add_stair(&StairSpec::straight(a, b, (0.0, 0.0), 0.0))
            .unwrap();
        let q = m.stair_quantities(id).unwrap();
        assert_eq!((q.risers, q.treads), (17, 16));
        assert_eq!(format!("{:.2}", q.riser * 1000.0), "176.47");
        assert!((q.tread - (0.63 - 6.0 / 17.0)).abs() < 1e-15);
        assert!((0.60..=0.65).contains(&q.comfort));
        let row: (i64, f64) = m
            .sql()
            .query_row(
                "SELECT risers, volume FROM stair_qty WHERE stair=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(row.0, 17);
        let mv: f64 = m.stair_meshes(id).unwrap().iter().map(|m| m.volume()).sum();
        assert!((mv - row.1).abs() < 1e-9);
        // 2R+T out of range: rejected without writing
        let mut bad = StairSpec::straight(a, b, (0.0, 0.0), 0.0);
        bad.tread = Some(0.35);
        assert!(m.add_stair(&bad).is_err());
        // a section along the flight sees the steps
        let v = m
            .section_view(
                &SectionSpec {
                    kind: ViewKind::Section,
                    name: "S".into(),
                    a: (-1.0, 0.0),
                    b: (6.0, 0.0),
                    depth: 5.0,
                    far_clip: true,
                    steps: vec![],
                },
                &[],
            )
            .unwrap();
        assert!(v
            .prims
            .iter()
            .any(|p| matches!(p, ViewPrim::SectionCut { table: "stair", .. })));
        let pl = m.stair_plan(id, a, 1.2).unwrap();
        let over = m.stairs_plan(a, 1.2).unwrap();
        let over = over.iter().filter(|p| matches!(p, crate::ViewPrim::Edge { class: crate::LineClass::Overhead, .. })).count();
        assert_eq!(over, pl.above.len(), "the steps above the cut are dashed");
        assert_eq!((pl.below.len(), pl.above.len()), (6, 11));
        m.assert_integrity();
    }

    #[test]
    fn spiral_stair_round_trips_and_builds_winders() {
        let (mut m, a, b) = model();
        let mut s = StairSpec::straight(a, b, (0.0, 0.0), 0.0);
        s.shape = Shape::Spiral { radius: 1.2, core: 0.3, turn: 4.5 };
        s.max_riser = 0.2;
        let id = m.add_stair(&s).unwrap();
        assert_eq!(m.stair(id).unwrap().shape, s.shape);
        let q = m.stair_quantities(id).unwrap();
        assert_eq!(q.risers, 15);
        assert!(q.walk_area > 0.0 && q.volume > 0.0);
        m.assert_integrity();
    }

    #[test]
    fn a_spiral_keeps_its_volume_unless_a_post_is_asked_for() {
        let (mut m, a, b) = model();
        let mut s = StairSpec::straight(a, b, (0.0, 0.0), 0.0);
        s.shape = Shape::Spiral { radius: 1.4, core: 0.2, turn: 4.5 };
        s.max_riser = 0.2;
        let id = m.add_stair(&s).unwrap();
        // a project made before the column: the stair reads without a post
        m.sql().execute_batch("ALTER TABLE stair DROP COLUMN spiral_post").unwrap();
        migrate(m.sql()).unwrap();
        assert!(!m.stair(id).unwrap().post);
        let bare = m.stair_quantities(id).unwrap().volume;
        assert_eq!(m.stair_meshes(id).unwrap().len(), m.stair_layout(id).unwrap().winders.len());
        s.post = true;
        m.update_stair(id, &s).unwrap();
        assert!(m.stair(id).unwrap().post);
        let post = std::f64::consts::PI * 0.2 * 0.2 * 3.0;
        assert!((m.stair_quantities(id).unwrap().volume - bare - post).abs() < 0.03 * post);
        m.undo().unwrap();
        assert!((m.stair_quantities(id).unwrap().volume - bare).abs() < 1e-9);
        m.assert_integrity();
    }

    #[test]
    fn spiral_stair_railings_wind_round_the_core_and_climb_to_the_top() {
        let (mut m, a, b) = model();
        let mut s = StairSpec::straight(a, b, (2.0, 1.0), 0.0);
        s.shape = Shape::Spiral { radius: 1.2, core: 0.3, turn: 4.5 };
        s.max_riser = 0.2;
        let st = m.add_stair(&s).unwrap();
        let top = m.stair_layout(st).unwrap().z.1;
        let [inner, outer] = m
            .add_stair_railings(st, &RailingSpec::new(a, RailingHost::Path(vec![])))
            .unwrap();
        for (id, rad) in [(inner, 0.3), (outer, 1.2)] {
            let p = m.railing_geom(id).unwrap().path;
            assert!(p.len() > 10, "railing {id}: {} points", p.len());
            for q in &p {
                assert!(((q.x - 2.0).hypot(q.y - 1.0) - rad).abs() < 1e-6, "railing {id} leaves radius {rad}: {q:?}");
            }
            assert!(p.windows(2).all(|w| w[1].z >= w[0].z - 1e-9), "railing {id} does not climb: {p:?}");
            assert!((p.last().unwrap().z - top).abs() < 1e-6, "railing {id} stops at {:?}, top {top}", p.last());
            assert!(m.railing_quantities(id).unwrap().posts >= 2, "railing {id} has no posts");
        }
        m.assert_integrity();
    }

    #[test]
    fn railings_along_l_stair_and_sketch() {
        let (mut m, a, b) = model();
        let mut s = StairSpec::straight(a, b, (0.0, 0.0), 0.0);
        s.shape = Shape::L {
            left: true,
            first: None,
        };
        s.stringer = Some((0.05, 0.3));
        let st = m.add_stair(&s).unwrap();
        let q = m.stair_quantities(st).unwrap();
        assert!(q.stringer_volume > 0.0 && q.landing_volume > 0.0);
        let [l, r] = m
            .add_stair_railings(st, &RailingSpec::new(a, RailingHost::Path(vec![])))
            .unwrap();
        assert!(m.railing_quantities(r).unwrap().length > m.railing_quantities(l).unwrap().length);
        assert!(matches!(m.delete_stair(st), Err(Error::Referenced { .. })));
        m.undo().unwrap();
        assert_eq!(
            m.sql()
                .query_row("SELECT count(*) FROM railing", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        let rid = m
            .add_railing(&RailingSpec::new(
                a,
                RailingHost::Path(vec![(0.0, 5.0, 0.0), (4.2, 5.0, 0.0)]),
            ))
            .unwrap();
        let q = m.railing_quantities(rid).unwrap();
        assert_eq!(q.posts, 6);
        assert_eq!(q.balusters, 30);
        let n: i64 = m
            .sql()
            .query_row(
                "SELECT posts FROM railing_qty WHERE railing=?1",
                [rid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 6);
        m.delete_stair(st).unwrap();
        m.assert_integrity();
    }
}
