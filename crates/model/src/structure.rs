// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Columns and beams: section types, instances, joints and deductions (schema 13).
//! Beam joints (in regeneration, not in the journal): an end at a column is cut at the column face; a shared
//! end of two beams is a mitre (or butt: one runs to the side face of the other, the other is extended);
//! an end on another beam's axis runs to its side face (cope: to the web with flanges notched).
//! Deductions: a wall goes around a column (layer volume - intersection), a structural column cuts the
//! slab, a slab cuts an architectural column, a slab cuts a beam (the part of the section within the slab).
//! Inclined columns and beams and arc beams do not take part in deductions.

use std::collections::{BTreeMap, HashMap};

use ddc_geom::member::{catalog, miter, Cap, Just, Member, Path, Shape};
use ddc_geom::mesh::Mesh;
use ddc_geom::{poly, v2, v3, V2, V3};
use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, Issue, Model};

#[derive(Clone, Debug, PartialEq)]
pub struct ColumnSpec {
    pub level: i64,
    /// Top level; None means the bottom level.
    pub top_level: Option<i64>,
    pub member_type: i64,
    pub structural: bool,
    pub at: (f64, f64),
    pub base_offset: f64,
    /// Top = top level elevation + top_offset.
    pub top_offset: f64,
    /// Section rotation, rad.
    pub rotation: f64,
    /// Top point of an inclined column; None means vertical.
    pub top_at: Option<(f64, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BeamJoin {
    #[default]
    Auto,
    Butt,
    Miter,
    Cope,
    None,
}

impl BeamJoin {
    pub fn text(self) -> &'static str {
        match self {
            BeamJoin::Auto => "auto",
            BeamJoin::Butt => "butt",
            BeamJoin::Miter => "miter",
            BeamJoin::Cope => "cope",
            BeamJoin::None => "none",
        }
    }
    pub fn parse(s: &str) -> BeamJoin {
        match s {
            "butt" => BeamJoin::Butt,
            "miter" => BeamJoin::Miter,
            "cope" => BeamJoin::Cope,
            "none" => BeamJoin::None,
            _ => BeamJoin::Auto,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct BeamSpec {
    pub level: i64,
    pub member_type: i64,
    /// Ends of the support line; z is from the level elevation.
    pub a: (f64, f64, f64),
    pub b: (f64, f64, f64),
    /// tan(angle/4) of the arc in plan (0 is straight); the arc is horizontal.
    pub bulge: f64,
    pub yjust: Just,
    pub zjust: Just,
    pub rotation: f64,
    /// Extension (+) / shortening (-) of the ends along the axis up to joints.
    pub start_ext: f64,
    pub end_ext: f64,
    pub join_start: BeamJoin,
    pub join_end: BeamJoin,
    /// Level the end `b` is attached to: the end keeps its height over that level (as a column's
    /// top does) and follows it when it moves. `b.2` stays the height over `level`.
    pub top_level: Option<i64>,
}

/// Member quantities: net volume = gross - deductions.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberQuantity {
    pub length: f64,
    pub volume: f64,
    pub cut: f64,
    pub surface: f64,
    pub material: String,
}

fn invalid<T>(m: String) -> Result<T, Error> {
    Err(Error::Invalid(m))
}

fn exists(db: &Connection, table: &str, id: i64) -> Result<bool, Error> {
    let mut st = db.prepare_cached(&format!("SELECT count(*) FROM {table} WHERE id=?1"))?;
    Ok(st.query_row([id], |r| r.get::<_, i64>(0))? > 0)
}

fn elevation(db: &Connection, level: i64) -> Result<f64, Error> {
    db.prepare_cached("SELECT elevation FROM level WHERE id=?1")
        .and_then(|mut st| st.query_row([level], |r| r.get(0)))
        .map_err(|_| Error::Invalid(format!("no such level {level}")))
}

pub(crate) fn check_column(db: &Connection, s: &ColumnSpec) -> Result<(), Error> {
    if !exists(db, "member_type", s.member_type)? {
        return invalid(format!("column: no member type {}", s.member_type));
    }
    let base = elevation(db, s.level)? + s.base_offset;
    let top = elevation(db, s.top_level.unwrap_or(s.level))? + s.top_offset;
    let fin = [s.at.0, s.at.1, s.base_offset, s.top_offset, s.rotation]
        .iter()
        .chain(s.top_at.iter().flat_map(|p| [&p.0, &p.1]))
        .all(|v| v.is_finite());
    if !fin || top - base < 1e-6 {
        return invalid(format!("column: top {top} must be above base {base}"));
    }
    Ok(())
}

/// Height of end `b` over the attached top level (0 without one): the stored attachment.
fn beam_top_offset(db: &Connection, s: &BeamSpec) -> Result<f64, Error> {
    Ok(match s.top_level {
        Some(t) => s.b.2 - (elevation(db, t)? - elevation(db, s.level)?),
        None => 0.0,
    })
}

/// Adds the top-level columns to beams of older files; they come last, as in a new file.
pub(crate) fn migrate_beam_top(db: &Connection) -> Result<(), Error> {
    for (col, def) in [("top_level", "INTEGER"), ("top_offset", "REAL NOT NULL DEFAULT 0")] {
        let n: i64 = db.query_row(
            "SELECT count(*) FROM pragma_table_info('beam') WHERE name=?1",
            [col],
            |r| r.get(0),
        )?;
        if n == 0 {
            db.execute_batch(&format!("ALTER TABLE beam ADD COLUMN {col} {def}"))?;
        }
    }
    Ok(())
}

/// Beams attached to a top level follow it: their `bz` is brought to the level's elevation plus
/// the stored offset after a level moved. Undo puts the rows back.
pub(crate) fn follow_levels(db: &Connection, mut inv: Inv) -> Result<Inv, Error> {
    let mut st = db.prepare(
        "SELECT b.id, t.elevation + b.top_offset - l.elevation FROM beam b          JOIN level l ON l.id=b.level JOIN level t ON t.id=b.top_level          WHERE abs(b.bz - (t.elevation + b.top_offset - l.elevation)) > 1e-9",
    )?;
    let rows: Vec<(i64, f64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    for (id, bz) in rows {
        inv = inv.restore(db, "beam", "id", id)?;
        db.execute("UPDATE beam SET bz=?2 WHERE id=?1", params![id, bz])?;
    }
    Ok(inv)
}

pub(crate) fn check_beam(db: &Connection, s: &BeamSpec) -> Result<(), Error> {
    if !exists(db, "member_type", s.member_type)? {
        return invalid(format!("beam: no member type {}", s.member_type));
    }
    if let Some(t) = s.top_level {
        elevation(db, t)?;
    }
    elevation(db, s.level)?;
    let v = [
        s.a.0,
        s.a.1,
        s.a.2,
        s.b.0,
        s.b.1,
        s.b.2,
        s.bulge,
        s.rotation,
        s.start_ext,
        s.end_ext,
    ];
    let d = ((s.b.0 - s.a.0).powi(2) + (s.b.1 - s.a.1).powi(2) + (s.b.2 - s.a.2).powi(2)).sqrt();
    if !v.iter().all(|x| x.is_finite()) || d < 1e-6 {
        return invalid("beam: zero length or non-finite".into());
    }
    if s.bulge != 0.0 && ((s.a.2 - s.b.2).abs() > 1e-9 || s.bulge.abs() > 1.0) {
        return invalid("beam arc: ends at one height, |bulge| <= 1".into());
    }
    if d + s.start_ext + s.end_ext < 1e-6 && s.bulge == 0.0 {
        return invalid("beam: extensions consume the whole length".into());
    }
    Ok(())
}

fn col_row(r: &rusqlite::Row) -> rusqlite::Result<(i64, ColumnSpec)> {
    let tx: Option<f64> = r.get(10)?;
    let ty: Option<f64> = r.get(11)?;
    Ok((
        r.get(0)?,
        ColumnSpec {
            level: r.get(1)?,
            top_level: r.get(2)?,
            member_type: r.get(3)?,
            structural: r.get::<_, i64>(4)? != 0,
            at: (r.get(5)?, r.get(6)?),
            base_offset: r.get(7)?,
            top_offset: r.get(8)?,
            rotation: r.get(9)?,
            top_at: tx.zip(ty),
        },
    ))
}

/// Column property: 1 takes the column's section off the rooms it stands in. Absent means no,
/// so the figures of earlier projects stay; columns placed by hand or by the assistant get 1.
pub const LIMITS_ROOMS: &str = "DDC_Column.LimitsRooms";

/// Plan sections at height `z` of the columns that limit rooms.
pub(crate) fn room_columns(db: &Connection, z: f64) -> Result<Vec<Vec<V2>>, Error> {
    let mut st = db.prepare_cached(&format!(
        "{COL_SEL} WHERE id IN (SELECT ref FROM prop WHERE kind='col' AND key=?1 AND value=1) ORDER BY id"
    ))?;
    let cols: Vec<(i64, ColumnSpec)> = st.query_map([LIMITS_ROOMS], col_row)?.collect::<Result<_, _>>()?;
    if cols.is_empty() {
        return Ok(vec![]);
    }
    let (ty, lv) = (types(db)?, levels(db)?);
    Ok(cols
        .iter()
        .filter_map(|(_, s)| column_member(ty.get(&s.member_type)?.0.clone(), s, &lv).plan_section(z))
        .collect())
}

/// Whether a change of column `id` can change a room: it has the switch, or it is gone.
pub(crate) fn column_touches_rooms(db: &Connection, id: i64) -> Result<bool, Error> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM prop WHERE kind='col' AND ref=?1 AND key=?2) \
             OR NOT EXISTS(SELECT 1 FROM col WHERE id=?1)",
        )?
        .query_row(params![id, LIMITS_ROOMS], |r| r.get(0))?)
}

/// Lowest and highest point of a stored column; None if it is gone.
pub(crate) fn column_rise(db: &Connection, id: i64) -> Result<Option<(f64, f64)>, Error> {
    let col = db.prepare_cached(&format!("{COL_SEL} WHERE id=?1"))?.query_row([id], col_row).optional()?;
    let Some((_, s)) = col else { return Ok(None) };
    let (ty, lv) = (types(db)?, levels(db)?);
    Ok(ty.get(&s.member_type).and_then(|t| column_member(t.0.clone(), &s, &lv).rise()))
}

/// The switch goes with its column: its number is given to the next one. Returns what undoes it.
pub(crate) fn drop_limits_rooms(db: &Connection, id: i64) -> Result<Inv, Error> {
    let old = crate::imported::prop_restore(db, "col", id, LIMITS_ROOMS)?;
    db.execute("DELETE FROM prop WHERE kind='col' AND ref=?1 AND key=?2", params![id, LIMITS_ROOMS])?;
    Ok(old)
}

fn put_limits_rooms(db: &Connection, id: i64, on: bool) -> Result<(), Error> {
    db.execute("DELETE FROM prop WHERE kind='col' AND ref=?1 AND key=?2", params![id, LIMITS_ROOMS])?;
    db.execute(
        "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('col',?1,?2,?3,'')",
        params![id, LIMITS_ROOMS, i64::from(on)],
    )?;
    Ok(())
}

const COL_SEL: &str =
    "SELECT id,level,top_level,mtype,structural,x,y,base_offset,top_offset,rotation,tx,ty FROM col";
const BEAM_SEL: &str = "SELECT id,level,mtype,ax,ay,az,bx,by,bz,bulge,yjust,zjust,rotation,start_ext,end_ext,join_start,join_end,top_level FROM beam";

fn beam_row(r: &rusqlite::Row) -> rusqlite::Result<(i64, BeamSpec)> {
    Ok((
        r.get(0)?,
        BeamSpec {
            level: r.get(1)?,
            member_type: r.get(2)?,
            a: (r.get(3)?, r.get(4)?, r.get(5)?),
            b: (r.get(6)?, r.get(7)?, r.get(8)?),
            bulge: r.get(9)?,
            yjust: Just::from_i(r.get(10)?),
            zjust: Just::from_i(r.get(11)?),
            rotation: r.get(12)?,
            start_ext: r.get(13)?,
            end_ext: r.get(14)?,
            join_start: BeamJoin::parse(&r.get::<_, String>(15)?),
            join_end: BeamJoin::parse(&r.get::<_, String>(16)?),
            top_level: r.get(17)?,
        },
    ))
}

pub(crate) fn insert_column(
    db: &Connection,
    s: &ColumnSpec,
    id: Option<i64>,
) -> Result<i64, Error> {
    db.prepare_cached(
        "INSERT OR REPLACE INTO col(id,level,top_level,mtype,structural,x,y,base_offset,top_offset,rotation,tx,ty) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
    )?
    .execute(params![
        id,
        s.level,
        s.top_level,
        s.member_type,
        s.structural as i64,
        s.at.0,
        s.at.1,
        s.base_offset,
        s.top_offset,
        s.rotation,
        s.top_at.map(|p| p.0),
        s.top_at.map(|p| p.1)
    ])?;
    Ok(db.last_insert_rowid())
}

pub(crate) fn insert_beam(db: &Connection, s: &BeamSpec, id: Option<i64>) -> Result<i64, Error> {
    let top_offset = beam_top_offset(db, s)?;
    db.prepare_cached(
        "INSERT OR REPLACE INTO beam(id,level,mtype,ax,ay,az,bx,by,bz,bulge,yjust,zjust,rotation,\
         start_ext,end_ext,join_start,join_end,top_level,top_offset) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
    )?
    .execute(params![
        id,
        s.level,
        s.member_type,
        s.a.0,
        s.a.1,
        s.a.2,
        s.b.0,
        s.b.1,
        s.b.2,
        s.bulge,
        s.yjust.to_i(),
        s.zjust.to_i(),
        s.rotation,
        s.start_ext,
        s.end_ext,
        s.join_start.text(),
        s.join_end.text(),
        s.top_level,
        top_offset
    ])?;
    Ok(db.last_insert_rowid())
}

/// A member after joints: kind, id, level, body, volume deduction.
pub(crate) struct Built {
    pub kind: &'static str,
    pub id: i64,
    pub level: i64,
    pub m: Member,
    pub cut: f64,
    pub structural: bool,
}

fn types(db: &Connection) -> Result<HashMap<i64, (Shape, String)>, Error> {
    let mut st = db.prepare("SELECT id, shape, material FROM member_type")?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out = HashMap::new();
    for r in rows {
        let (id, s, mat) = r?;
        let sh = Shape::parse(&s)
            .ok_or_else(|| Error::Geom(format!("member type {id}: bad shape '{s}'")))?;
        out.insert(id, (sh, mat));
    }
    Ok(out)
}

fn levels(db: &Connection) -> Result<HashMap<i64, f64>, Error> {
    let mut st = db.prepare("SELECT id, elevation FROM level")?;
    let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(r.collect::<Result<_, _>>()?)
}

fn column_member(sh: Shape, s: &ColumnSpec, lv: &HashMap<i64, f64>) -> Member {
    let z0 = lv.get(&s.level).copied().unwrap_or(0.0) + s.base_offset;
    let z1 = lv
        .get(&s.top_level.unwrap_or(s.level))
        .copied()
        .unwrap_or(0.0)
        + s.top_offset;
    let t = s.top_at.unwrap_or(s.at);
    Member {
        shape: sh,
        path: Path::Line {
            a: v3(s.at.0, s.at.1, z0),
            b: v3(t.0, t.1, z1),
        },
        rotation: s.rotation,
        yjust: Just::Center,
        zjust: Just::Center,
        column: true,
        start: None,
        end: None,
        folds: Default::default(),
    }
}

fn beam_member(sh: Shape, s: &BeamSpec, lv: &HashMap<i64, f64>) -> Member {
    let e = lv.get(&s.level).copied().unwrap_or(0.0);
    let (mut a, mut b) = (v3(s.a.0, s.a.1, e + s.a.2), v3(s.b.0, s.b.1, e + s.b.2));
    let path = if s.bulge != 0.0 {
        Path::Arc {
            a,
            b,
            bulge: s.bulge,
        }
    } else {
        let u = (b - a).normalized();
        a = a - u * s.start_ext;
        b = b + u * s.end_ext;
        Path::Line { a, b }
    };
    Member {
        shape: sh,
        path,
        rotation: s.rotation,
        yjust: s.yjust,
        zjust: s.zjust,
        column: false,
        start: None,
        end: None,
        folds: Default::default(),
    }
}

fn ends(m: &Member) -> (V3, V3) {
    match m.path {
        Path::Line { a, b } | Path::Arc { a, b, .. } => (a, b),
    }
}

fn flat(p: V3) -> V2 {
    v2(p.x, p.y)
}

/// Of the beams that meet in a point (index, direction away from it) the two that run on in one line
/// and count as one beam: the deepest pair, then the widest, then the first.
fn through_pair(node: &[(usize, V3)], of: &[Member]) -> Option<(usize, usize)> {
    let mut best: Option<((f64, f64), (usize, usize))> = None;
    for (n, a) in node.iter().enumerate() {
        for b in &node[n + 1..] {
            if a.1.dot(b.1) > -0.9998 || flat(a.1).len() < 0.34 {
                continue;
            }
            let (s, t) = (of[a.0].shape.size(), of[b.0].shape.size());
            let size = (s.1.max(t.1), s.0.max(t.0));
            if best.is_none_or(|x| size > x.0) {
                best = Some((size, (a.0, b.0)));
            }
        }
    }
    best.map(|b| b.1)
}

/// The face of beam `j` on the side of point `body` (the y-face of the extents, or the web if `web`).
fn side_face(j: &Member, p: V3, body: V3, web: bool) -> Option<(Cap, f64)> {
    let u = j.axis_dir()?;
    let uh = v3(u.x, u.y, 0.0);
    if uh.len() < 1e-9 {
        return None;
    }
    let uh = uh.normalized();
    let ey = v3(-uh.y, uh.x, 0.0);
    let (lo, hi) = j.extents();
    let s = if (body - p).dot(ey) >= 0.0 { 1.0 } else { -1.0 };
    let (a, _) = ends(j);
    let q = a + uh * (p - a).dot(uh);
    let mid = (lo.x + hi.x) / 2.0;
    let half = (hi.x - lo.x) / 2.0;
    let off = if web {
        let (tw, _) = j.shape.web_flange()?;
        mid + s * tw / 2.0
    } else {
        mid + s * half
    };
    let f = v3(q.x + ey.x * off, q.y + ey.y * off, p.z);
    Some((
        Cap { p: f, n: ey },
        half - j.shape.web_flange().map_or(half, |w| w.0 / 2.0),
    ))
}

/// Outward normal of the column face the axis leaves at `q` along `away`; the whole column lies behind
/// it. None for a re-entrant section and for an axis that nearly grazes the face.
fn column_face(ring: &[V2], round: Option<V2>, q: V2, away: V3) -> Option<V3> {
    let along = |n: V2| n.x * away.x + n.y * away.y;
    let steep = |n: V2| (along(n) > 0.34).then_some(v3(n.x, n.y, 0.0));
    if let Some(c) = round {
        let r = q - c;
        return if r.len() > 1e-9 { steep(r * (1.0 / r.len())) } else { None };
    }
    let k = ring.len();
    let edge = |i: usize| ring[(i + 1) % k] - ring[i];
    let turn = |i: usize| edge(i).cross(edge((i + 1) % k));
    let ccw = (0..k).all(|i| turn(i) >= -1e-12);
    if !ccw && !(0..k).all(|i| turn(i) <= 1e-12) {
        return None;
    }
    let mut best: Option<V2> = None;
    for i in 0..k {
        let (d, r) = (edge(i), q - ring[i]);
        let len = d.len();
        if len < 1e-9 || (d.cross(r) / len).abs() > 1e-6 || r.dot(d) < -1e-6 * len || r.dot(d) > (len + 1e-6) * len {
            continue;
        }
        let n = v2(d.y, -d.x) * (if ccw { 1.0 } else { -1.0 } / len);
        if best.is_none_or(|b| along(n) > along(b)) {
            best = Some(n);
        }
    }
    best.and_then(steep)
}

/// Vertical cuts and no turn of the section: the planes of such a joint cross in plan alone.
fn plumb(m: &Member) -> bool {
    !m.column && m.rotation.abs() < 1e-12 && m.axis_dir().is_some_and(|d| d.z.abs() < 1e-9)
}

/// Counter-clockwise turn in plan from `a` to `b`, 0 up to a full turn.
fn turn(a: V3, b: V3) -> f64 {
    (a.x * b.y - a.y * b.x).atan2(a.x * b.x + a.y * b.y).rem_euclid(std::f64::consts::TAU)
}

/// The end of the beam at node `p`, leaving it along `away`, under the cuts `planes` at once: of all
/// of them the one that takes most counts, each across its own part of the width. Returns the plane
/// of the leftmost part and the dividing lines; None when one would take half the beam or more.
fn joint_end(me: &Member, p: V3, away: V3, planes: &[Cap], length: f64) -> Option<(Cap, Vec<(f64, Cap)>)> {
    let u = me.axis_dir()?;
    let left = v2(-u.y, u.x);
    let take = |c: &Cap, y: f64| {
        let q = v3(p.x + left.x * y, p.y + left.y * y, c.p.z);
        c.n.dot(c.p - q) / c.n.dot(away)
    };
    let (lo, hi) = me.extents();
    let mut at = vec![lo.x, hi.x];
    for (i, a) in planes.iter().enumerate() {
        for b in &planes[i + 1..] {
            // both distances run straight across the width
            let (d0, d1) = (take(a, 0.0) - take(b, 0.0), take(a, 1.0) - take(b, 1.0));
            if (d0 - d1).abs() > 1e-9 {
                let y = d0 / (d0 - d1);
                if y > lo.x + 1e-7 && y < hi.x - 1e-7 {
                    at.push(y);
                }
            }
        }
    }
    at.sort_by(f64::total_cmp);
    let mut parts: Vec<(f64, usize)> = vec![];
    for w in at.windows(2) {
        let mid = (w[0] + w[1]) / 2.0;
        let best = (0..planes.len()).max_by(|&i, &j| take(&planes[i], mid).total_cmp(&take(&planes[j], mid)))?;
        if w.iter().any(|&y| take(&planes[best], y) > 0.5 * length) {
            return None;
        }
        match parts.last_mut() {
            Some(last) if last.1 == best => last.0 = w[1],
            _ => parts.push((w[1], best)),
        }
    }
    let base = parts.pop()?.1;
    Some((planes[base], parts.into_iter().map(|(y, i)| (y, planes[i])).collect()))
}

/// A flat cell grid for neighbour search (element extents).
struct Grid {
    cell: f64,
    map: HashMap<(i64, i64), Vec<usize>>,
}

impl Grid {
    fn new(cell: f64) -> Self {
        Grid {
            cell,
            map: HashMap::new(),
        }
    }
    fn range(&self, b: [f64; 4]) -> (i64, i64, i64, i64) {
        let f = |v: f64| (v / self.cell).floor() as i64;
        (f(b[0]), f(b[1]), f(b[2]), f(b[3]))
    }
    fn insert(&mut self, b: [f64; 4], v: usize) {
        let (x0, y0, x1, y1) = self.range(b);
        for x in x0..=x1.min(x0 + 64) {
            for y in y0..=y1.min(y0 + 64) {
                self.map.entry((x, y)).or_default().push(v);
            }
        }
    }
    fn near(&self, p: V2) -> &[usize] {
        let (x, y, _, _) = self.range([p.x, p.y, p.x, p.y]);
        self.map.get(&(x, y)).map_or(&[], |v| v.as_slice())
    }
}

/// Beam joints: ends against columns and each other; flange notch deduction.
fn resolve_joins(built: &mut [Built], beams: &[(i64, BeamSpec)]) {
    let cols: Vec<(Vec<V2>, f64, f64, Option<V2>)> = built
        .iter()
        .filter(|b| b.kind == "column")
        .filter_map(|b| {
            let (a, t) = ends(&b.m);
            if flat(a) != flat(t) {
                return None;
            }
            let r = b.m.plan_section((a.z + t.z) / 2.0)?;
            let round = matches!(b.m.shape, Shape::Circle { .. } | Shape::Pipe { .. });
            Some((r, a.z, t.z, round.then(|| flat(a))))
        })
        .collect();
    let mut cgrid = Grid::new(4.0);
    for (i, c) in cols.iter().enumerate() {
        cgrid.insert(bbox(&c.0), i);
    }
    let first_beam = built
        .iter()
        .position(|b| b.kind == "beam")
        .unwrap_or(built.len());
    let snapshot: Vec<Member> = built[first_beam..].iter().map(|b| b.m.clone()).collect();
    let tol = 1e-6;
    let key = |p: V3| {
        (
            (p.x / tol).round() as i64,
            (p.y / tol).round() as i64,
            (p.z / tol).round() as i64,
        )
    };
    let mut at_end: HashMap<(i64, i64, i64), Vec<(usize, bool)>> = HashMap::new();
    let mut bgrid = Grid::new(4.0);
    for (j, om) in snapshot.iter().enumerate() {
        if om.axis_dir().is_none() {
            continue;
        }
        let (oa, ob) = ends(om);
        at_end.entry(key(oa)).or_default().push((j, true));
        at_end.entry(key(ob)).or_default().push((j, false));
        let (w, _) = om.shape.size();
        let b = bbox(&[flat(oa), flat(ob)]);
        bgrid.insert([b[0] - w, b[1] - w, b[2] + w, b[3] + w], j);
    }
    for (i, (_, spec)) in beams.iter().enumerate() {
        let me = &snapshot[i];
        let Some(u) = me.axis_dir() else { continue };
        let (a, b) = ends(me);
        let mut cut = 0.0;
        let mut caps: [Option<Cap>; 2] = [None, None];
        let mut folds: [Vec<(f64, Cap)>; 2] = Default::default();
        for (k, (p, body, mode)) in [(a, b, spec.join_start), (b, a, spec.join_end)]
            .into_iter()
            .enumerate()
        {
            if mode == BeamJoin::None {
                continue;
            }
            let fwd = if k == 0 { -u } else { u }; // towards the joint
            let mates: Vec<(usize, bool, V3)> = at_end
                .get(&key(p))
                .into_iter()
                .flatten()
                .filter(|(j, _)| *j != i)
                .filter_map(|&(j, s)| snapshot[j].axis_dir().map(|d| (j, s, if s { d } else { -d })))
                .collect();
            let join = |j: usize, s: bool| if s { beams[j].1.join_start } else { beams[j].1.join_end };
            let mitres = |m: BeamJoin| matches!(m, BeamJoin::Auto | BeamJoin::Miter);
            // mitre planes against the neighbours at the node, where all of them are plain cuts
            let away = -fwd;
            let bisector = |d: V3| Cap { p, n: d - away };
            let sides: Vec<(f64, V3)> = if plumb(me) && mitres(mode) {
                mates
                    .iter()
                    .filter(|m| plumb(&snapshot[m.0]) && mitres(join(m.0, m.1)))
                    .map(|m| (turn(away, m.2), m.2))
                    .filter(|m| m.0 > 0.17 && m.0 < std::f64::consts::TAU - 0.17)
                    .collect()
            } else {
                vec![]
            };
            // column
            let host = cgrid
                .near(flat(p))
                .iter()
                .map(|&c| &cols[c])
                .find(|(r, z0, z1, _)| {
                    p.z >= z0 - tol
                        && p.z <= z1 + tol
                        && ddc_geom::predicates::point_in_ring(flat(p), r) >= 0
                });
            if let Some((ring, _, _, round)) = host {
                let iv = poly::inside_intervals(flat(a), flat(b), std::slice::from_ref(ring));
                let t = if k == 0 {
                    iv.iter().find(|w| w.0 <= 1e-9).map(|w| w.1)
                } else {
                    iv.iter().find(|w| w.1 >= 1.0 - 1e-9).map(|w| w.0)
                };
                if let Some(t) = t {
                    let q = a + (b - a) * t;
                    let away = if k == 0 { u } else { -u };
                    let (w, h) = me.shape.size();
                    let rest = (b - a).len() * if k == 0 { 1.0 - t } else { t };
                    // a short beam could run out within its slanting end
                    let face = (rest > 3.0 * w.max(h)).then(|| column_face(ring, *round, flat(q), away)).flatten();
                    let end = Cap { p: q, n: -face.unwrap_or(away) };
                    caps[k] = Some(end);
                    // beams that would still overlap beside the column are mitred there
                    let near = |a: &&(f64, V3), b: &&(f64, V3)| a.0.total_cmp(&b.0);
                    let inner = |s: &&(f64, V3)| s.0 < std::f64::consts::PI - 1e-3;
                    let ccw = sides.iter().filter(inner).min_by(near);
                    let cw = sides.iter().filter(|s| s.0 > std::f64::consts::PI + 1e-3).max_by(near);
                    let mut planes = vec![end];
                    planes.extend(ccw.into_iter().chain(cw).map(|s| bisector(s.1)));
                    if planes.len() > 1 {
                        if let Some((base, parts)) = joint_end(me, p, away, &planes, (b - a).len()) {
                            (caps[k], folds[k]) = (Some(base), parts);
                        }
                    }
                    continue;
                }
            }
            // shared end of another beam
            let auto = |j: usize, s: bool| join(j, s) == BeamJoin::Auto;
            let mut other_end = mates.first().map(|m| (m.0, m.1));
            if mates.len() > 1 && mode == BeamJoin::Auto && mates.iter().all(|m| auto(m.0, m.1)) {
                let mut node: Vec<(usize, V3)> = mates.iter().map(|m| (m.0, m.2)).collect();
                node.push((i, -fwd));
                node.sort_by_key(|n| n.0);
                if let Some((g, h)) = through_pair(&node, &snapshot) {
                    let (dir, own) = (flat(node.iter().find(|n| n.0 == g).map_or(fwd, |n| n.1)), flat(fwd));
                    if i == g || i == h {
                        let mate = if i == g { h } else { g };
                        other_end = mates.iter().find(|m| m.0 == mate).map(|m| (m.0, m.1));
                    } else if own.len() > 0.34 && dir.cross(own).abs() > 0.34 * dir.len() * own.len() {
                        // not for a beam that stands or lies along the pair in plan: its side cannot end it
                        let wide = if snapshot[h].shape.size().0 > snapshot[g].shape.size().0 { h } else { g };
                        if let Some((cap, _)) = side_face(&snapshot[wide], p, body, false) {
                            caps[k] = Some(cap);
                            continue;
                        }
                    }
                } else if sides.len() == mates.len() {
                    // no two run on in one line: each end is mitred with both its neighbours
                    let near = |a: &&(f64, V3), b: &&(f64, V3)| a.0.total_cmp(&b.0);
                    let (ccw, cw) = (sides.iter().min_by(near), sides.iter().max_by(near));
                    if let (Some(ccw), Some(cw)) = (ccw, cw) {
                        // section y is left of a→b: the counter-clockwise neighbour at the start only
                        let (left, right) = if k == 0 { (ccw.1, cw.1) } else { (cw.1, ccw.1) };
                        caps[k] = Some(bisector(left));
                        folds[k] = vec![(0.0, bisector(right))];
                        continue;
                    }
                }
            }
            if let Some((j, at_start)) = other_end {
                let om = &snapshot[j];
                let Some(ou) = om.axis_dir() else {
                    continue;
                };
                let omode = if at_start {
                    beams[j].1.join_start
                } else {
                    beams[j].1.join_end
                };
                let o_away = if at_start { ou } else { -ou };
                caps[k] = if mode == BeamJoin::Butt
                    || (mode == BeamJoin::Cope && omode != BeamJoin::Butt)
                {
                    side_face(om, p, body, false).map(|c| c.0)
                } else if omode == BeamJoin::Butt || omode == BeamJoin::Cope {
                    let (w, _) = om.shape.size();
                    Some(Cap {
                        p: p + fwd * (w / 2.0),
                        n: fwd,
                    })
                } else {
                    Some(miter(p, fwd, o_away))
                };
                continue;
            }
            // end on another beam's axis (T)
            for &j in bgrid.near(flat(p)) {
                if j == i {
                    continue;
                }
                let om = &snapshot[j];
                let (Some(ou), (oa, ob)) = (om.axis_dir(), ends(om)) else {
                    continue;
                };
                let d = p - oa;
                let along = d.dot(ou);
                let perp = d - ou * along;
                let (lo, hi) = om.extents();
                if along <= tol
                    || along >= (ob - oa).len() - tol
                    || v3(perp.x, perp.y, 0.0).len() > tol
                    || perp.z < lo.y - tol
                    || perp.z > hi.y + tol
                {
                    continue;
                }
                let web = mode == BeamJoin::Cope && om.shape.web_flange().is_some();
                if let Some((cap, flange)) = side_face(om, p, body, web) {
                    caps[k] = Some(cap);
                    if web {
                        let (_, tf) = om.shape.web_flange().unwrap();
                        let (z0, z1) = (oa.z + lo.y + tf, oa.z + hi.y - tf);
                        if let Some(inside) = me.band_area(z0, z1) {
                            cut += flange * (me.shape.area() - inside);
                        }
                    }
                }
                break;
            }
        }
        let bm = &mut built[first_beam + i];
        bm.m.start = caps[0].or(bm.m.start);
        bm.m.end = caps[1].or(bm.m.end);
        bm.m.folds = folds;
        bm.cut += cut;
    }
}

#[cfg(test)]
thread_local! {
    /// Assemblies of all members made by this thread.
    static BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// All members with joints (columns, then beams by id).
pub(crate) fn build_all(db: &Connection) -> Result<Vec<Built>, Error> {
    #[cfg(test)]
    BUILDS.set(BUILDS.get() + 1);
    let ty = types(db)?;
    let lv = levels(db)?;
    let mut out = vec![];
    let mut st = db.prepare(&format!("{COL_SEL} ORDER BY id"))?;
    let cols: Vec<(i64, ColumnSpec)> = st.query_map([], col_row)?.collect::<Result<_, _>>()?;
    for (id, s) in cols {
        let (sh, _) = ty
            .get(&s.member_type)
            .cloned()
            .ok_or_else(|| Error::Geom(format!("column {id}: no type")))?;
        out.push(Built {
            kind: "column",
            id,
            level: s.level,
            m: column_member(sh, &s, &lv),
            cut: 0.0,
            structural: s.structural,
        });
    }
    let mut st = db.prepare(&format!("{BEAM_SEL} ORDER BY id"))?;
    let beams: Vec<(i64, BeamSpec)> = st.query_map([], beam_row)?.collect::<Result<_, _>>()?;
    for (id, s) in &beams {
        let (sh, _) = ty
            .get(&s.member_type)
            .cloned()
            .ok_or_else(|| Error::Geom(format!("beam {id}: no type")))?;
        out.push(Built {
            kind: "beam",
            id: *id,
            level: s.level,
            m: beam_member(sh, s, &lv),
            cut: 0.0,
            structural: true,
        });
    }
    resolve_joins(&mut out, &beams);
    Ok(out)
}

/// Location line of a beam (absolute heights) and the depth of its section.
pub(crate) struct BeamLine {
    pub id: i64,
    pub a: V3,
    pub b: V3,
    pub arc: bool,
    pub depth: f64,
}

pub(crate) fn beam_lines(db: &Connection) -> Result<Vec<BeamLine>, Error> {
    let mut st = db.prepare(&format!("{BEAM_SEL} ORDER BY id"))?;
    let rows: Vec<(i64, BeamSpec)> = st.query_map([], beam_row)?.collect::<Result<_, _>>()?;
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let (ty, lv) = (types(db)?, levels(db)?);
    let line = |(id, s): (i64, BeamSpec)| {
        let e = lv.get(&s.level).copied().unwrap_or(0.0);
        BeamLine {
            id,
            a: v3(s.a.0, s.a.1, e + s.a.2),
            b: v3(s.b.0, s.b.1, e + s.b.2),
            arc: s.bulge != 0.0,
            depth: ty.get(&s.member_type).map_or(0.0, |t| t.0.size().1),
        }
    };
    Ok(rows.into_iter().map(line).collect())
}

/// Plan section, bottom and top of an upright column; None for an inclined one.
pub(crate) fn column_section(db: &Connection, id: i64) -> Result<Option<(Vec<V2>, f64, f64)>, Error> {
    let (_, s) = db.query_row(&format!("{COL_SEL} WHERE id=?1"), [id], col_row)?;
    let Some((sh, _)) = types(db)?.remove(&s.member_type) else {
        return Ok(None);
    };
    let m = column_member(sh, &s, &levels(db)?);
    let (a, t) = ends(&m);
    if flat(a) != flat(t) {
        return Ok(None);
    }
    Ok(m.plan_section((a.z + t.z) / 2.0).map(|r| (r, a.z.min(t.z), a.z.max(t.z))))
}

/// Slab: id, rings, top, layer thicknesses (top to bottom); inclined ones are skipped. `only`
/// restricts to these slabs (by ascending id).
pub(crate) fn flat_slabs(
    db: &Connection,
    only: Option<&std::collections::BTreeSet<i64>>,
) -> Result<Vec<FlatSlab>, Error> {
    let rows: Vec<(i64, f64)> = match only {
        None => {
            let mut st = db.prepare(
                "SELECT s.id, l.elevation + s.offset FROM slab s JOIN level l ON l.id = s.level \
                 WHERE s.slope IS NULL ORDER BY s.id",
            )?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            v
        }
        Some(ids) => {
            let mut st = db.prepare_cached(
                "SELECT l.elevation + s.offset FROM slab s JOIN level l ON l.id = s.level \
                 WHERE s.slope IS NULL AND s.id=?1",
            )?;
            let mut v = vec![];
            for &id in ids {
                if let Some(top) = st.query_row([id], |r| r.get::<_, f64>(0)).optional()? {
                    v.push((id, top));
                }
            }
            v
        }
    };
    let mut out = vec![];
    for (id, top) in rows {
        let rings: Vec<Vec<V2>> = crate::slabs::rings(db, id)?
            .into_iter()
            .map(|r| r.into_iter().map(|p| v2(p.0, p.1)).collect())
            .collect();
        let mut ls = db.prepare_cached(
            "SELECT l.thickness FROM slab s JOIN slab_type_layer l ON l.stype = s.stype WHERE s.id=?1 ORDER BY l.pos",
        )?;
        let th: Vec<f64> = ls
            .query_map([id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        out.push((id, rings, top, th));
    }
    Ok(out)
}

fn z_overlap(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0.0)
}

pub(crate) fn bbox(r: &[V2]) -> [f64; 4] {
    r.iter()
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
            [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
        })
}

pub(crate) fn boxes_meet(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// A vertical column: convex section pieces, area correction (circle), extents, z.
pub(crate) fn column_plan(m: &Member) -> Option<ColPlan> {
    let (a, b) = ends(m);
    if flat(a) != flat(b) {
        return None;
    }
    let sec = m.plan_section((a.z + b.z) / 2.0)?;
    // circle/pipe: the outer-outline polygon is scaled to the exact section area
    let ratio = m.shape.area() / poly::area(&sec).abs().max(1e-300);
    Some((poly::convex_pieces(&sec), ratio, bbox(&sec), (a.z, b.z)))
}

/// Vertical columns: (plan section, bottom, top, load-bearing), a deduction for voids.
pub(crate) fn column_prisms(db: &Connection) -> Result<Vec<(Vec<V2>, f64, f64, bool)>, Error> {
    let n: i64 = db.query_row("SELECT count(*) FROM col", [], |r| r.get(0))?;
    if n == 0 {
        return Ok(vec![]);
    }
    let built = match build_all(db) {
        Ok(b) => b,
        Err(Error::Geom(_)) => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    Ok(built
        .iter()
        .filter(|b| b.kind == "column")
        .filter_map(|b| {
            let (a, e) = ends(&b.m);
            if flat(a) != flat(e) {
                return None;
            }
            let sec = b.m.plan_section((a.z + e.z) / 2.0)?;
            Some((sec, a.z.min(e.z), a.z.max(e.z), b.structural))
        })
        .collect())
}

/// Top and bottom of a wall that is not a plain prism, above its base.
struct WallEnds {
    a: V2,
    dir: V2,
    arc: Option<ddc_geom::arc::ArcAxis>,
    top: Vec<(f64, f64)>,
    /// Own top of the core layers, and which layers they are.
    core: Option<Vec<(f64, f64)>>,
    is_core: Vec<bool>,
    base: Vec<(f64, f64)>,
}

impl WallEnds {
    /// `None` for a wall with a flat top and bottom.
    fn read(db: &Connection, shapes: &mut crate::cuts::Shapes, wall: i64) -> Result<Option<Self>, Error> {
        type Row = ([f64; 6], i64, Option<String>, Option<String>);
        let (g, wtype, top, core): Row = db
            .prepare_cached("SELECT ax,ay,bx,by,bulge,height,wtype,top_profile,top_core FROM wall WHERE id=?1")?
            .query_row([wall], |r| {
                let g = [r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?];
                Ok((g, r.get(6)?, r.get(7)?, r.get(8)?))
            })?;
        let line = |t: Option<String>| t.as_deref().and_then(crate::walls::parse_top_profile);
        let top = line(top);
        // the quantities know a raised bottom on straight walls only
        let base = match g[4] == 0.0 {
            true => crate::cuts::base_profile(db, shapes, wall)?,
            false => None,
        };
        if top.is_none() && base.is_none() {
            return Ok(None);
        }
        let core = top.as_ref().and(line(core));
        let is_core = match core {
            Some(_) => crate::layer_core::wall_core(db, wtype)?,
            None => vec![],
        };
        let (a, b) = (v2(g[0], g[1]), v2(g[2], g[3]));
        Ok(Some(Self {
            a,
            dir: (b - a) * (1.0 / (b - a).len().max(1e-300)),
            arc: match g[4] == 0.0 {
                true => None,
                false => ddc_geom::arc::ArcAxis::new(a, b, g[4], ddc_geom::Tol::default()).ok(),
            },
            top: top.unwrap_or_else(|| vec![(0.0, g[5])]),
            core,
            is_core,
            base: base.unwrap_or_else(|| vec![(0.0, 0.0)]),
        }))
    }

    fn top_of(&self, pos: i64) -> &Vec<(f64, f64)> {
        match (&self.core, self.is_core.get(pos as usize)) {
            (Some(c), Some(true)) => c,
            _ => &self.top,
        }
    }

    /// Layer `pos` of the wall standing on `z`.
    fn shape(&self, pos: i64, z: f64) -> ddc_geom::crossing::Shape<'_> {
        ddc_geom::crossing::Shape {
            a: self.a,
            dir: self.dir,
            arc: self.arc.as_ref(),
            base: z,
            height: 0.0,
            top: Some(self.top_of(pos)),
            foot: Some(&self.base),
        }
    }

    /// Volume of the section `pieces` between the heights `z` above the wall base inside layer `pos`.
    fn overlap(&self, pos: i64, rings: &[Vec<V2>], pieces: &[Vec<V2>], z: (f64, f64)) -> f64 {
        let top = self.top_of(pos);
        let (lo, hi) = (z.0.min(z.1), z.0.max(z.1));
        let [top, base] = [top, &self.base].map(|l| ddc_geom::top::clamped(l, lo, hi));
        let under = |r: &[V2], line: &[(f64, f64)]| match &self.arc {
            Some(ax) => ddc_geom::top::integral_arc(r, poly::area(r).abs(), ax, line),
            None => ddc_geom::top::integral(r, self.a, self.dir, line).abs(),
        };
        let mut sum = 0.0;
        for ring in rings {
            for piece in pieces {
                let r = poly::clip_convex(ring, piece);
                if r.len() >= 3 {
                    // a hole runs the other way round
                    sum += poly::area(&r).signum() * (under(&r, &top) - under(&r, &base));
                }
            }
        }
        sum.abs()
    }
}

fn region_overlap(rings: &[Vec<V2>], pieces: &[Vec<V2>]) -> f64 {
    let pb =
        pieces
            .iter()
            .map(|p| bbox(p))
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            });
    // rings that miss the section box add nothing; a section box inside the outer ring and clear
    // of its edges (no hole near) overlaps whole — no clipping (hundreds of members per edit)
    let near: Vec<usize> = (0..rings.len())
        .filter(|&i| boxes_meet(bbox(&rings[i]), pb))
        .collect();
    if near == [0]
        && !ring_hits_box(&rings[0], pb)
        && poly::contains(
            &rings[..1],
            v2((pb[0] + pb[2]) / 2.0, (pb[1] + pb[3]) / 2.0),
        )
    {
        return pieces.iter().map(|p| poly::area(p)).sum::<f64>().abs();
    }
    near.iter()
        .map(|&i| poly::overlap_area(&rings[i], pieces))
        .sum::<f64>()
        .abs()
}

/// Some edge of `r` touches the box (Liang–Barsky clip of each edge).
fn ring_hits_box(r: &[V2], b: [f64; 4]) -> bool {
    (0..r.len()).any(|i| {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        let d = q - p;
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        for (den, num) in [
            (-d.x, p.x - b[0]),
            (d.x, b[2] - p.x),
            (-d.y, p.y - b[1]),
            (d.y, b[3] - p.y),
        ] {
            if den == 0.0 {
                if num < 0.0 {
                    return false;
                }
            } else {
                let t = num / den;
                if den < 0.0 {
                    t0 = t0.max(t);
                } else {
                    t1 = t1.min(t);
                }
            }
        }
        t0 <= t1
    })
}

/// Volume an upright column takes out of a layer of a wall or slab.
pub(crate) struct ColumnCut {
    /// "wall" or "slab".
    pub kind: &'static str,
    pub host: i64,
    pub pos: i64,
    pub col: i64,
    pub volume: f64,
}

/// A column that stands in a wall or slab without a join: the takeoff leaves `volume` out of the
/// element, its body stays whole.
#[derive(Clone, Debug, PartialEq)]
pub struct LooseColumn {
    /// "wall" or "slab".
    pub kind: &'static str,
    pub host: i64,
    pub column: i64,
    pub volume: f64,
}

/// What an upright column shares with the layers of a flat slab: (layer, volume).
fn slab_share((pieces, ratio, bb, zr): &ColPlan, (_, rings, top, th): &FlatSlab) -> Vec<(i64, f64)> {
    let total: f64 = th.iter().sum();
    if z_overlap(*zr, (top - total, *top)) <= 0.0 || !boxes_meet(*bb, bbox(&rings[0])) {
        return vec![];
    }
    let area = region_overlap(rings, pieces) * ratio;
    if area <= 0.0 {
        return vec![];
    }
    let mut z = *top;
    let mut out = vec![];
    for (pos, t) in th.iter().enumerate() {
        let v = area * z_overlap(*zr, (z - t, z));
        z -= t;
        if v > 0.0 {
            out.push((pos as i64, v));
        }
    }
    out
}

/// Tiers of a stacked wall and the thickness its layers are drawn with; `None` for any other wall.
type Stack = Option<(Vec<ddc_geom::wall_edit::Tier>, f64)>;

fn stack_of(db: &Connection, wall: i64, height: f64) -> Result<Stack, Error> {
    let Some(tiers) = crate::wall_edit::wall_tiers(db, wall, height)? else {
        return Ok(None);
    };
    let wtype: i64 =
        db.prepare_cached("SELECT wtype FROM wall WHERE id=?1")?.query_row([wall], |r| r.get(0))?;
    let drawn = Model::type_thickness(db, wtype)?.iter().sum();
    Ok(Some((tiers.into_iter().map(|t| t.0).collect(), drawn)))
}

/// Plan section of a vertical column: convex pieces, area correction, extents, z.
pub(crate) type ColPlan = (Vec<Vec<V2>>, f64, [f64; 4], (f64, f64));
/// A flat slab: id, rings, top, layer thicknesses (top to bottom).
pub(crate) type FlatSlab = (i64, Vec<Vec<V2>>, f64, Vec<f64>);
/// Extents of the slab's outer outline, and the bottom and top of its thickness.
pub(crate) type SlabBox = ([f64; 4], f64, f64);

pub(crate) fn slab_box(s: &FlatSlab) -> Option<SlabBox> {
    let bb = bbox(s.1.first()?);
    Some((bb, s.2 - s.3.iter().sum::<f64>(), s.2))
}

/// Member quantities; returns the built columns and beams (for schema 26 structure).
/// `walls` are wall layers, `rewritten` are slabs with just-recomputed quantities:
/// the column deduction goes only into fresh rows (a repeated recompute does not accumulate it). The second
/// value is joint deductions per member (before slabs), the third is flat slab extents, if they were read
/// (for the partial-recompute index).
pub(crate) fn regenerate(
    db: &Connection,
    walls: &[&[crate::walls::WallLayer]],
    rewritten: &std::collections::HashSet<i64>,
) -> Result<(Vec<Built>, Vec<f64>, Option<Vec<(i64, SlabBox)>>, Vec<ColumnCut>), Error> {
    db.execute("DELETE FROM member_qty", [])?;
    let has: i64 = db.query_row(
        "SELECT (SELECT count(*) FROM col) + (SELECT count(*) FROM beam)",
        [],
        |r| r.get(0),
    )?;
    if has == 0 {
        return Ok((vec![], vec![], None, vec![]));
    }
    let mut built = build_all(db)?;
    let joins: Vec<f64> = built.iter().map(|b| b.cut).collect();
    let slabs = flat_slabs(db, None)?;
    let plans: Vec<(usize, ColPlan)> = built
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind == "column")
        .filter_map(|(i, b)| column_plan(&b.m).map(|p| (i, p)))
        .collect();
    let plans: Vec<(usize, &ColPlan)> = plans.iter().map(|(i, p)| (*i, p)).collect();
    let sub: Vec<&FlatSlab> = slabs.iter().filter(|s| rewritten.contains(&s.0)).collect();
    let all: Vec<&FlatSlab> = slabs.iter().collect();
    let taken = apply(db, &mut built, &plans, walls, &sub, &all, None)?;
    let boxes = slabs
        .iter()
        .filter_map(|s| slab_box(s).map(|b| (s.0, b)))
        .collect();
    Ok((built, joins, Some(boxes), taken))
}

/// What upright columns take out of walls and slabs, written nowhere. Arguments as in [`apply`].
fn column_cuts(
    db: &Connection,
    built: &[Built],
    plans: &[(usize, &ColPlan)],
    walls: &[&[crate::walls::WallLayer]],
    sub: &[&FlatSlab],
) -> Result<Vec<ColumnCut>, Error> {
    let mut taken = vec![];
    for &(i, plan) in plans.iter().filter(|p| built[p.0].structural) {
        for s in sub {
            for (pos, volume) in slab_share(plan, s) {
                taken.push(ColumnCut { kind: "slab", host: s.0, pos, col: built[i].id, volume });
            }
        }
    }
    // walls go around columns
    if !plans.is_empty() {
        let mut shapes = crate::cuts::Shapes::default();
        let mut ends: HashMap<i64, Option<WallEnds>> = HashMap::new();
        // a stacked wall has a row per tier, not per layer: the plan area its layers share with a
        // column (by wall and place in `plans`, with the wall base) is taken from the tiers below
        let mut stacks: HashMap<i64, Stack> = HashMap::new();
        let mut shared: BTreeMap<(i64, usize), (f64, f64)> = BTreeMap::new();
        for (wall, pos, rings, z0, z1, crossed) in walls.iter().copied().flatten() {
            let wb = rings.iter().map(|r| bbox(r)).fold(
                [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
                |a, b| {
                    [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ]
                },
            );
            for (k, &(i, (pieces, ratio, bb, zr))) in plans.iter().enumerate() {
                if !boxes_meet(wb, *bb) {
                    continue;
                }
                if !stacks.contains_key(wall) {
                    stacks.insert(*wall, stack_of(db, *wall, z1 - z0)?);
                }
                if stacks[wall].is_some() {
                    shared.entry((*wall, k)).or_insert((0.0, *z0)).0 += region_overlap(rings, pieces) * ratio;
                    continue;
                }
                if !ends.contains_key(wall) {
                    ends.insert(*wall, WallEnds::read(db, &mut shapes, *wall)?);
                }
                let v = match &ends[wall] {
                    Some(e) => e.overlap(*pos, rings, pieces, (zr.0 - z0, zr.1 - z0)) * ratio,
                    None => region_overlap(rings, pieces) * ratio * z_overlap(*zr, (*z0, *z1)),
                };
                // where another wall runs through, this one has nothing left to give
                let v = match crossed.is_empty() {
                    true => v,
                    false => {
                        let shape = ends[wall].as_ref().map(|e| e.shape(*pos, *z0));
                        let both = if shape.is_some() { *zr } else { (zr.0.max(*z0), zr.1.min(*z1)) };
                        v - ddc_geom::crossing::taken(rings, pieces, both, *pos as usize, crossed, shape.as_ref()) * ratio
                    }
                };
                if v > 0.0 {
                    taken.push(ColumnCut { kind: "wall", host: *wall, pos: *pos, col: built[i].id, volume: v });
                }
            }
        }
        for ((wall, k), (area, z0)) in shared {
            let Some(Some((tiers, drawn))) = stacks.get(&wall) else { continue };
            let (i, (pieces, ratio, _, zr)) = plans[k];
            let section = pieces.iter().map(|p| poly::area(p)).sum::<f64>().abs() * ratio;
            for (n, t) in tiers.iter().enumerate() {
                // the share of the tier's thickness, never more than the whole column
                let v = (area * t.thickness / drawn).min(section) * z_overlap(*zr, (z0 + t.z0, z0 + t.z1));
                if v > 0.0 {
                    let pos = crate::wall_edit::TIER_POS + n as i64;
                    taken.push(ColumnCut { kind: "wall", host: wall, pos, col: built[i].id, volume: v });
                }
            }
        }
    }
    Ok(taken)
}

/// Deductions and `member_qty` over the recompute area. `plans` are all vertical columns (index into
/// `built`), `walls` are wall layers with fresh quantities, `sub` are slabs with fresh
/// quantities (load-bearing column deduction), `cut` are slabs for deductions of `members` (None means
/// all members; their rows are rewritten). Traversal order is as in a full recompute (by id).
pub(crate) fn apply(
    db: &Connection,
    built: &mut [Built],
    plans: &[(usize, &ColPlan)],
    walls: &[&[crate::walls::WallLayer]],
    sub: &[&FlatSlab],
    cut: &[&FlatSlab],
    members: Option<&std::collections::HashSet<(&'static str, i64)>>,
) -> Result<Vec<ColumnCut>, Error> {
    // what structural columns take out of slabs, and all columns out of walls
    let taken = column_cuts(db, built, plans, walls, sub)?;
    for c in &taken {
        let sql = match c.kind {
            "wall" => "UPDATE wall_qty SET volume = volume - ?3 WHERE wall=?1 AND pos=?2",
            _ => "UPDATE slab_qty SET volume = volume - ?3 WHERE slab=?1 AND pos=?2",
        };
        db.prepare_cached(sql)?.execute(params![c.host, c.pos, c.volume])?;
    }
    let redo = |b: &Built| members.map_or(true, |s| s.contains(&(b.kind, b.id)));
    // a slab cuts an architectural column
    for &(i, plan) in plans {
        if built[i].structural || !redo(&built[i]) {
            continue;
        }
        for s in cut {
            for (_, v) in slab_share(plan, s) {
                built[i].cut += v;
            }
        }
    }
    // beams within slab thickness
    for b in built.iter_mut().filter(|b| b.kind == "beam") {
        if !redo(&*b) {
            continue;
        }
        let Some((p, q)) = b.m.axis_ends() else {
            continue;
        };
        let l = (q - p).len();
        let seg_bb = bbox(&[flat(p), flat(q)]);
        for s in cut {
            let (rings, top, th) = (&s.1, s.2, &s.3);
            if !boxes_meet(seg_bb, bbox(&rings[0])) {
                continue;
            }
            let t: f64 = th.iter().sum();
            let Some(band) = b.m.band_area(top - t, top) else {
                continue;
            };
            if band <= 0.0 {
                continue;
            }
            let inside: f64 = poly::inside_intervals(flat(p), flat(q), rings)
                .iter()
                .map(|w| (w.1 - w.0) * l)
                .sum();
            b.cut += band * inside;
        }
    }
    let mut ins = db.prepare_cached("INSERT INTO member_qty VALUES (?1,?2,?3,?4,?5,?6)")?;
    let (tick, mut told) = (crate::tick::current(), 0);
    for b in built.iter() {
        if !redo(b) {
            continue;
        }
        if members.is_some() {
            db.prepare_cached("DELETE FROM member_qty WHERE kind=?1 AND ref=?2")?
                .execute(params![b.kind, b.id])?;
        }
        let q = b.m.quantities();
        // the outline has no root fillets, the steel does
        let gross = q.volume * ddc_geom::steel::rolled::fillet_factor(&b.m.shape);
        // overlapping slabs or columns deduct the same stretch twice: never more than the member has
        let cut = if b.cut >= q.volume { gross.max(0.0) } else { b.cut };
        ins.execute(params![b.kind, b.id, q.length, gross - cut, q.surface, cut])?;
        told += 1;
        if let Some(t) = &tick {
            t("member", told, built.len() as u64);
        }
    }
    Ok(taken)
}

/// Plan extents of a beam axis (to find slabs for deduction).
pub(crate) fn beam_box(m: &Member) -> Option<[f64; 4]> {
    let (p, q) = m.axis_ends()?;
    Some(bbox(&[flat(p), flat(q)]))
}

pub(crate) fn issues(db: &Connection) -> Result<Vec<Issue>, Error> {
    let mut out = vec![];
    for (table, kind) in [("col", "column"), ("beam", "beam")] {
        let mut st = db.prepare(&format!(
            "SELECT id FROM {table} WHERE id NOT IN (SELECT ref FROM member_qty WHERE kind='{kind}') ORDER BY id"
        ))?;
        for id in st.query_map([], |r| r.get::<_, i64>(0))? {
            out.push(Issue {
                table: table.into(),
                id: id?,
                problem: format!("{kind} without quantities"),
            });
        }
        let mut st = db.prepare(&format!(
            "SELECT rowid FROM member_qty WHERE kind='{kind}' AND ref NOT IN (SELECT id FROM {table})"
        ))?;
        for id in st.query_map([], |r| r.get::<_, i64>(0))? {
            out.push(Issue {
                table: "member_qty".into(),
                id: id?,
                problem: format!("ref -> missing {table}"),
            });
        }
    }
    let mut st = db.prepare("SELECT id, shape FROM member_type ORDER BY id")?;
    for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
        let (id, s) = r?;
        if Shape::parse(&s)
            .map(|s| s.check())
            .is_none_or(|c| c.is_err())
        {
            out.push(Issue {
                table: "member_type".into(),
                id,
                problem: format!("bad shape '{s}'"),
            });
        }
    }
    out.extend(crate::roofs::issues(db)?);
    Ok(out)
}

/// Bar type of a model that has none: name, section, material.
pub fn standard_member_type() -> (&'static str, Shape, &'static str) {
    ("R 400x400", Shape::Rect { b: 0.4, h: 0.4 }, "Steel")
}

/// Floor type of a model that has none: name, layers.
pub fn standard_slab_type() -> (&'static str, Vec<crate::LayerSpec>) {
    ("200", vec![crate::LayerSpec { material: "concrete".into(), thickness: 0.2 }])
}

impl Model {
    /// Columns that stand in walls and slabs they are not joined to, by element.
    pub fn columns_without_join(&self) -> Result<Vec<LooseColumn>, Error> {
        let db = &self.db;
        if !db.query_row("SELECT EXISTS(SELECT 1 FROM col)", [], |r| r.get::<_, bool>(0))? {
            return Ok(vec![]);
        }
        let built = match build_all(db) {
            Ok(b) => b,
            Err(Error::Geom(_)) => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let plans: Vec<(usize, ColPlan)> = built
            .iter()
            .enumerate()
            .filter(|(_, b)| b.kind == "column")
            .filter_map(|(i, b)| column_plan(&b.m).map(|p| (i, p)))
            .collect();
        let plans: Vec<(usize, &ColPlan)> = plans.iter().map(|(i, p)| (*i, p)).collect();
        // a level that cannot be measured has no deduction either
        let levels: Vec<crate::walls::LevelWalls> = crate::walls::levels(db)?
            .into_iter()
            .filter_map(|(l, e)| crate::walls::level_walls(db, l, e).ok())
            .collect();
        let walls: Vec<&[crate::walls::WallLayer]> = levels.iter().map(|l| &l.layers[..]).collect();
        let slabs = flat_slabs(db, None)?;
        let sub: Vec<&FlatSlab> = slabs.iter().collect();
        let joined = crate::mass::column_joins(db)?;
        let mut sums: BTreeMap<(&'static str, i64, i64), f64> = BTreeMap::new();
        for c in column_cuts(db, &built, &plans, &walls, &sub)? {
            if !joined.contains(&(c.kind, c.host, c.col)) {
                *sums.entry((c.kind, c.host, c.col)).or_default() += c.volume;
            }
        }
        Ok(sums.into_iter().map(|((kind, host, column), volume)| LooseColumn { kind, host, column, volume }).collect())
    }
}

impl Model {
    /// A member type: section + material.
    pub fn add_member_type(
        &mut self,
        name: &str,
        shape: &Shape,
        material: &str,
    ) -> Result<i64, Error> {
        shape.check().map_err(Error::Invalid)?;
        let text = shape.text();
        let material = crate::material_look::assign("member", material, name);
        let material = material.as_str();
        self.op("member_type_add", |db| {
            crate::types::refuse_taken_name(db, "member_type", name)?;
            db.execute(
                "INSERT INTO member_type(name, shape, material) VALUES (?1,?2,?3)",
                params![name, text, material],
            )?;
            let id = db.last_insert_rowid();
            let mut inv = Inv::default().delete("member_type", "id", id);
            // the row that open would add from the text: a saved and reopened file stays row for row
            if !material.trim().is_empty() && crate::materials::row_id(db, material)?.is_none() {
                let spec = crate::materials::material_defaults(material);
                crate::materials::insert_spec_ignore(db, &spec)?;
                inv = inv.delete("material", "id", db.last_insert_rowid());
            }
            Ok((id, id, inv))
        })
    }

    /// Bar type used when none is named: the first of the model, else the standard one, made
    /// here (`true`).
    pub fn default_member_type(&mut self) -> Result<(i64, bool), Error> {
        let first: Option<i64> = self.db.query_row("SELECT min(id) FROM member_type", [], |r| r.get(0))?;
        match first {
            Some(id) => Ok((id, false)),
            None => {
                let (name, shape, material) = standard_member_type();
                Ok((self.add_member_type(name, &shape, material)?, true))
            }
        }
    }

    /// Floor, roof and ceiling type used when none is named, as [`Model::default_member_type`].
    pub fn default_slab_type(&mut self) -> Result<(i64, bool), Error> {
        let first: Option<i64> = self.db.query_row("SELECT min(id) FROM slab_type", [], |r| r.get(0))?;
        match first {
            Some(id) => Ok((id, false)),
            None => {
                let (name, layers) = standard_slab_type();
                Ok((self.add_slab_type(name, &layers)?, true))
            }
        }
    }

    /// A type from the size catalog (`ddc_geom::member::catalog`), material is steel.
    pub fn add_catalog_member_type(&mut self, name: &str) -> Result<i64, Error> {
        let found = catalog().into_iter().find(|c| c.0 == name).map(|c| c.1);
        let Some(s) = found.or_else(|| ddc_geom::steel::sections::find(name)) else {
            return invalid(format!("no catalog section '{name}'"));
        };
        self.add_member_type(name, &s, "Steel")
    }

    pub fn member_types(&self) -> Result<Vec<(i64, String, Shape, String)>, Error> {
        let mut st = self
            .db
            .prepare("SELECT id, name, shape, material FROM member_type ORDER BY id")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut out = vec![];
        for r in rows {
            let (id, n, s, m) = r?;
            if let Some(sh) = Shape::parse(&s) {
                out.push((id, n, sh, m));
            }
        }
        Ok(out)
    }

    pub fn delete_member_type(&mut self, id: i64) -> Result<(), Error> {
        self.delete_ref("member_type", "member_type_delete", id, &[])
    }

    pub fn add_column(&mut self, s: &ColumnSpec) -> Result<i64, Error> {
        Ok(self.add_columns(std::slice::from_ref(s))?[0])
    }

    /// Several columns in one operation (one undo).
    pub fn add_columns(&mut self, ss: &[ColumnSpec]) -> Result<Vec<i64>, Error> {
        for s in ss {
            check_column(&self.db, s)?;
        }
        self.op("col_add", |db| {
            let mut ids = vec![];
            let mut inv = Inv::default();
            for s in ss {
                let id = insert_column(db, s, None)?;
                inv = inv.delete("col", "id", id);
                ids.push(id);
            }
            let first = ids.first().copied().unwrap_or(0);
            Ok((ids, first, inv))
        })
    }

    /// [`Self::add_columns`] for columns a user places: each takes its section off its rooms.
    pub fn add_room_columns(&mut self, ss: &[ColumnSpec]) -> Result<Vec<i64>, Error> {
        for s in ss {
            check_column(&self.db, s)?;
        }
        self.op("col_add", |db| {
            let mut ids = vec![];
            let mut inv = Inv::default();
            for s in ss {
                let id = insert_column(db, s, None)?;
                // a number used before may still carry the switch of the deleted column
                let old = crate::imported::prop_restore(db, "col", id, LIMITS_ROOMS)?;
                put_limits_rooms(db, id, true)?;
                inv = inv.delete("col", "id", id).then(old);
                ids.push(id);
            }
            let first = ids.first().copied().unwrap_or(0);
            Ok((ids, first, inv))
        })
    }

    pub fn column_limits_rooms(&self, id: i64) -> Result<bool, Error> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM prop WHERE kind='col' AND ref=?1 AND key=?2 AND value=1)",
            params![id, LIMITS_ROOMS],
            |r| r.get(0),
        )?)
    }

    pub fn set_column_limits_rooms(&mut self, id: i64, on: bool) -> Result<(), Error> {
        self.op("col_edit", |db| {
            if !exists(db, "col", id)? {
                return invalid(format!("no such column {id}"));
            }
            // a stored "off" reads as none, and undo keeps it: the recompute then sees the column
            db.execute(
                "INSERT INTO prop(kind,ref,key,value,unit) SELECT 'col',?1,?2,0,'' WHERE NOT EXISTS\
                 (SELECT 1 FROM prop WHERE kind='col' AND ref=?1 AND key=?2)",
                params![id, LIMITS_ROOMS],
            )?;
            // the column row is written too: the recompute looks at it, not at properties
            let inv = Inv::default()
                .restore(db, "col", "id", id)?
                .then(crate::imported::prop_restore(db, "col", id, LIMITS_ROOMS)?);
            put_limits_rooms(db, id, on)?;
            db.execute("UPDATE col SET id=id WHERE id=?1", [id])?;
            Ok(((), id, inv))
        })
    }

    pub fn update_column(&mut self, id: i64, s: &ColumnSpec) -> Result<(), Error> {
        check_column(&self.db, s)?;
        self.op("col_edit", |db| {
            if !exists(db, "col", id)? {
                return invalid(format!("no such column {id}"));
            }
            let inv = Inv::default().restore(db, "col", "id", id)?;
            insert_column(db, s, Some(id))?;
            Ok(((), id, inv))
        })
    }

    pub fn delete_column(&mut self, id: i64) -> Result<(), Error> {
        self.op("col_delete", |db| {
            let inv = Inv::default().restore(db, "col", "id", id)?;
            if db.execute("DELETE FROM col WHERE id=?1", [id])? == 0 {
                return invalid(format!("no such column {id}"));
            }
            Ok(((), id, inv.then(drop_limits_rooms(db, id)?)))
        })
    }

    pub fn column(&self, id: i64) -> Result<ColumnSpec, Error> {
        Ok(self
            .db
            .query_row(&format!("{COL_SEL} WHERE id=?1"), [id], col_row)?
            .1)
    }

    pub fn add_beam(&mut self, s: &BeamSpec) -> Result<i64, Error> {
        Ok(self.add_beams(std::slice::from_ref(s))?[0])
    }

    pub fn add_beams(&mut self, ss: &[BeamSpec]) -> Result<Vec<i64>, Error> {
        for s in ss {
            check_beam(&self.db, s)?;
        }
        self.op("beam_add", |db| {
            let mut ids = vec![];
            let mut inv = Inv::default();
            for s in ss {
                let id = insert_beam(db, s, None)?;
                inv = inv.delete("beam", "id", id);
                ids.push(id);
            }
            let first = ids.first().copied().unwrap_or(0);
            Ok((ids, first, inv))
        })
    }

    pub fn update_beam(&mut self, id: i64, s: &BeamSpec) -> Result<(), Error> {
        check_beam(&self.db, s)?;
        self.op("beam_edit", |db| {
            if !exists(db, "beam", id)? {
                return invalid(format!("no such beam {id}"));
            }
            let inv = Inv::default().restore(db, "beam", "id", id)?;
            insert_beam(db, s, Some(id))?;
            Ok(((), id, inv))
        })
    }

    pub fn delete_beam(&mut self, id: i64) -> Result<(), Error> {
        self.op("beam_delete", |db| {
            let inv = Inv::default().restore(db, "beam", "id", id)?;
            if db.execute("DELETE FROM beam WHERE id=?1", [id])? == 0 {
                return invalid(format!("no such beam {id}"));
            }
            let inv = crate::recipe::unlink(db, "beam", id, inv)?;
            Ok(((), id, inv))
        })
    }

    /// Beams of one level with their ids.
    pub fn beams_on(&self, level: i64) -> Result<Vec<(i64, BeamSpec)>, Error> {
        let mut st = self.db.prepare(&format!("{BEAM_SEL} ORDER BY id"))?;
        let all = st.query_map([], beam_row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(all.into_iter().filter(|b| b.1.level == level).collect())
    }

    pub fn beam(&self, id: i64) -> Result<BeamSpec, Error> {
        Ok(self
            .db
            .query_row(&format!("{BEAM_SEL} WHERE id=?1"), [id], beam_row)?
            .1)
    }

    fn member_qty(&self, kind: &str, id: i64) -> Result<MemberQuantity, Error> {
        let (table, tcol) = if kind == "column" {
            ("col", "mtype")
        } else {
            ("beam", "mtype")
        };
        Ok(self.db.query_row(
            &format!(
                "SELECT q.length, q.volume, q.cut, q.surface, t.material FROM member_qty q \
                 JOIN {table} e ON e.id = q.ref JOIN member_type t ON t.id = e.{tcol} \
                 WHERE q.kind=?1 AND q.ref=?2"
            ),
            params![kind, id],
            |r| {
                Ok(MemberQuantity {
                    length: r.get(0)?,
                    volume: r.get(1)?,
                    cut: r.get(2)?,
                    surface: r.get(3)?,
                    material: r.get(4)?,
                })
            },
        )?)
    }

    pub fn column_quantities(&self, id: i64) -> Result<MemberQuantity, Error> {
        self.member_qty("column", id)
    }

    pub fn beam_quantities(&self, id: i64) -> Result<MemberQuantity, Error> {
        self.member_qty("beam", id)
    }

    /// Bodies of all members after joints: (column | beam, id, level, mesh).
    pub fn member_meshes(&self) -> Result<Vec<(&'static str, i64, i64, Mesh)>, Error> {
        Ok(build_all(&self.db)?
            .into_iter()
            .map(|b| (b.kind, b.id, b.level, b.m.mesh()))
            .collect())
    }

    /// A member body after joints (`kind` is column | beam).
    pub fn member_mesh(&self, kind: &str, id: i64) -> Result<Mesh, Error> {
        // the kept assembly: building every member for each one asked makes a tower quadratic
        let mesh = |all: &[Built]| all.iter().find(|b| b.kind == kind && b.id == id).map(|b| b.m.mesh());
        let found = match self.struct_build() {
            Ok(b) => mesh(&b.members),
            // a broken footing or truss does not take the members along
            Err(_) => mesh(&build_all(&self.db)?),
        };
        found.ok_or_else(|| Error::Invalid(format!("no such {kind} {id}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerSpec, SlabSpec, WallSpec};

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

    /// A slab of 10 x 6 m, 0.05 + 0.2 m thick, and a column of 0.4 x 0.4 m through it.
    fn slab_with_column() -> (Model, i64, i64) {
        let (mut m, l0, l1) = setup();
        let lay = |t: f64| LayerSpec { material: format!("M{t}"), thickness: t };
        let slab_type = m.add_slab_type("S", &[lay(0.05), lay(0.2)]).unwrap();
        let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
        let s = m.add_slab(&SlabSpec { level: l0, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
        let t = m.add_member_type("C", &Shape::Rect { b: 0.4, h: 0.4 }, "concrete").unwrap();
        let c = m.add_column(&ColumnSpec { base_offset: -0.5, ..col(l0, l1, t, (5.0, 3.0)) }).unwrap();
        (m, s, c)
    }

    fn slab_vols(m: &Model, s: i64) -> Vec<f64> {
        let mut st = m.sql().prepare("SELECT volume FROM slab_qty WHERE slab=?1 ORDER BY pos").unwrap();
        let rows = st.query_map([s], |r| r.get(0)).unwrap();
        rows.map(|v| v.unwrap()).collect()
    }

    fn slab_is(m: &Model, s: i64, hand: [f64; 2], what: &str) {
        let v = slab_vols(m, s);
        assert_eq!(v.len(), 2, "{what}");
        assert!(v.iter().zip(hand).all(|(a, b)| (a - b).abs() < 1e-6), "{what}: {v:?}, by hand {hand:?}");
    }

    /// By hand: layers of 3 and 12 m3, the column takes 0.16 x 0.05 and 0.16 x 0.2 m3, once.
    #[test]
    fn a_column_comes_off_a_slab_once_joined_or_not() {
        let hand = [2.992, 11.968];
        let (mut m, s, c) = slab_with_column();
        slab_is(&m, s, hand, "no join");
        let loose = m.columns_without_join().unwrap();
        assert_eq!(loose.len(), 1, "{loose:?}");
        assert_eq!((loose[0].kind, loose[0].host, loose[0].column), ("slab", s, c));
        assert!((loose[0].volume - 0.04).abs() < 1e-9, "{loose:?}");

        m.join_geometry(("col", c), ("slab", s)).unwrap();
        slab_is(&m, s, hand, "joined");
        let body = m.joined_body("slab", s).unwrap().volume();
        assert!((body - 14.96).abs() < 1e-6, "body {body}");
        assert_eq!(m.columns_without_join().unwrap(), vec![]);

        m.unjoin_geometry(("col", c), ("slab", s)).unwrap();
        slab_is(&m, s, hand, "join taken away");
    }

    #[test]
    fn a_slab_that_cuts_the_column_stays_whole() {
        let (mut m, s, c) = slab_with_column();
        m.cut_geometry(("slab", s), ("col", c)).unwrap();
        slab_is(&m, s, [3.0, 12.0], "the slab cuts");
        assert_eq!(m.columns_without_join().unwrap(), vec![]);
    }

    /// A project of an earlier version took the joined column out of the slab twice.
    #[test]
    fn the_slab_of_an_older_project_is_named_with_both_volumes() {
        let (mut m, s, c) = slab_with_column();
        m.join_geometry(("col", c), ("slab", s)).unwrap();
        m.sql().execute_batch("UPDATE slab_qty SET volume=volume*14.96/15; PRAGMA user_version=0").unwrap();
        let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
        assert!(m.old_figures() && m.take_refigured().is_none());
        m.recalculate().unwrap();
        slab_is(&m, s, [2.992, 11.968], "recalculated");
        let said = m.take_refigured().unwrap();
        let of = said.changes.iter().find(|c| c.kind == "slab" && c.id == s && c.measure == crate::QtyMeasure::Volume);
        let of = of.unwrap_or_else(|| panic!("{:?}", said.changes));
        assert!((of.old - 14.920107).abs() < 1e-5 && (of.new - 14.96).abs() < 1e-6, "{of:?}");
        assert!(m.take_refigured().is_none(), "said once");
    }

    fn setup() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        let l1 = m.add_level("L1", 3.0).unwrap();
        (m, l0, l1)
    }

    fn col(level: i64, top: i64, t: i64, at: (f64, f64)) -> ColumnSpec {
        ColumnSpec {
            level,
            top_level: Some(top),
            member_type: t,
            structural: true,
            at,
            base_offset: 0.0,
            top_offset: 0.0,
            rotation: 0.0,
            top_at: None,
        }
    }

    fn beam(level: i64, t: i64, a: (f64, f64, f64), b: (f64, f64, f64)) -> BeamSpec {
        BeamSpec {
            top_level: None,
            level,
            member_type: t,
            a,
            b,
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Pos,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        }
    }

    #[test]
    fn a_file_of_2_1_5_is_weighed_anew_from_the_tables() {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        let ipe = m.add_catalog_member_type("IPE 300").unwrap();
        let id = m.add_beam(&beam(l0, ipe, (0.0, 0.0, 3.0), (6.0, 0.0, 3.0))).unwrap();
        let section = ddc_geom::steel::rolled::find("IPE 300").unwrap();
        // as 2.1.5 left it: plate volume, its stamp, no seal of this version
        m.sql().execute("UPDATE member_qty SET volume=?1", [section.shape.area() * 6.0]).unwrap();
        m.sql().execute("UPDATE meta SET value='ddc 2.1.5' WHERE key='writer_stamp'", []).unwrap();
        m.sql().execute_batch("PRAGMA user_version=0").unwrap();
        let bytes = m.to_bytes().unwrap();

        let mut m = Model::from_bytes(&bytes).unwrap();
        near(m.beam_quantities(id).unwrap().volume, section.shape.area() * 6.0, "opening counts nothing");
        assert!(m.weigh_anew().unwrap());
        near(m.beam_quantities(id).unwrap().volume, section.props.area * 6.0, "from the table");
        assert!(m.old_figures() && m.weights_refigured());
        assert!(!m.weigh_anew().unwrap(), "once");
    }

    #[test]
    fn rolled_members_weigh_what_their_table_says_less_what_is_cut_off() {
        let (mut m, l0, l1) = setup();
        let ipe = m.add_catalog_member_type("IPE 300").unwrap();
        let c = m.add_member_type("C", &Shape::Rect { b: 0.4, h: 0.4 }, "Concrete").unwrap();
        let p = ddc_geom::steel::rolled::find("IPE 300").unwrap().props;
        let free = m.add_beam(&beam(l0, ipe, (0.0, 5.0, 3.0), (6.0, 5.0, 3.0))).unwrap();
        let q = m.beam_quantities(free).unwrap();
        near(q.volume, p.area * 6.0, "volume with fillets");
        near(m.member_weight("beam", free).unwrap().unwrap(), p.mass * 6.0, "kg");
        m.add_column(&col(l0, l1, c, (0.0, 0.0))).unwrap();
        m.add_column(&col(l0, l1, c, (6.0, 0.0))).unwrap();
        let held = m.add_beam(&beam(l0, ipe, (0.0, 0.0, 3.0), (6.0, 0.0, 3.0))).unwrap();
        near(m.beam_quantities(held).unwrap().volume, p.area * 5.6, "cut back at the columns");
    }

    /// Two beams run through a node and a third comes from the side: it ends at their face,
    /// whatever the order they were drawn in.
    #[test]
    fn a_third_beam_ends_at_the_side_of_two_in_line() {
        let ends = [(4.0, 0.0), (-3.0, 0.0), (0.0, 5.0)];
        for order in [[0, 1, 2], [0, 2, 1], [2, 0, 1]] {
            let (mut m, l0, _) = setup();
            let t = m.add_member_type("R", &Shape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
            for i in order {
                let (x, y) = ends[i];
                let id = m.add_beam(&beam(l0, t, (0., 0., 3.), (x, y, 3.))).unwrap();
                assert!(id > 0);
            }
            let all: Vec<i64> = {
                let mut st = m.sql().prepare("SELECT id FROM beam ORDER BY id").unwrap();
                let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
                v
            };
            for (id, i) in all.into_iter().zip(order) {
                let l = [4.0, 3.0, 5.0 - 0.15][i];
                near(m.beam_quantities(id).unwrap().volume, l * 0.15, &format!("beam {i} of {order:?}"));
            }
        }
    }

    /// A main beam split at the node with a secondary beam on each side, also in line: the deeper pair
    /// runs through, both secondaries end at its side.
    #[test]
    fn two_secondary_beams_end_at_the_deeper_main_beam() {
        let ends = [(4.0, 0.0), (-3.0, 0.0), (0.0, 5.0), (0.0, -2.0)];
        for order in [[0, 1, 2, 3], [2, 3, 0, 1], [3, 0, 2, 1]] {
            let (mut m, l0, _) = setup();
            let main = m.add_member_type("M", &Shape::Rect { b: 0.3, h: 0.6 }, "Concrete").unwrap();
            let side = m.add_member_type("S", &Shape::Rect { b: 0.2, h: 0.4 }, "Concrete").unwrap();
            for i in order {
                let (x, y) = ends[i];
                let t = if i < 2 { main } else { side };
                let id = m.add_beam(&beam(l0, t, (0., 0., 3.), (x, y, 3.))).unwrap();
                let _ = id;
            }
            let ids: Vec<i64> = {
                let mut st = m.sql().prepare("SELECT id FROM beam ORDER BY id").unwrap();
                let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
                v
            };
            for (id, i) in ids.into_iter().zip(order) {
                let v = [4.0 * 0.18, 3.0 * 0.18, 4.85 * 0.08, 1.85 * 0.08][i];
                near(m.beam_quantities(id).unwrap().volume, v, &format!("beam {i} of {order:?}"));
            }
        }
    }

    /// A chord split at a truss node with a diagonal and an upright above it: no side of the chord can
    /// end them, they are mitred and keep a finite body.
    #[test]
    fn a_diagonal_over_a_split_chord_keeps_its_body() {
        for up in [(3.0, 0.0, 6.0), (0.0, 0.0, 6.0)] {
            let (mut m, l0, _) = setup();
            let t = m.add_member_type("R", &Shape::Rect { b: 0.1, h: 0.1 }, "Steel").unwrap();
            for to in [(4.0, 0.0, 3.0), (-3.0, 0.0, 3.0), up] {
                m.add_beam(&beam(l0, t, (0., 0., 3.), to)).unwrap();
            }
            let id: i64 = m.sql().query_row("SELECT max(id) FROM beam", [], |r| r.get(0)).unwrap();
            let hand = (up.0 * up.0 + 9.0_f64).sqrt() * 0.01;
            let v = m.beam_quantities(id).unwrap().volume;
            assert!((v / hand - 1.0).abs() < 0.1, "{up:?}: {v} against {hand}");
            let b = m.member_mesh("beam", id).unwrap();
            assert!(b.positions.iter().all(|p| p.len() < 10.0), "{up:?}");
        }
    }

    #[test]
    fn column_wrapped_by_wall_and_undo() {
        let (mut m, l0, l1) = setup();
        let wt = m
            .add_wall_type(
                "W200",
                &[LayerSpec {
                    material: "Brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let w = m
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (6.0, 0.0),
                level: l0,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        let before: f64 = wall_vol(&m, w);
        near(before, 6.0 * 0.2 * 3.0, "wall");
        let t = m.add_catalog_member_type("R 400x400").unwrap();
        // 0.4x0.4 column on the wall axis: overlap 0.4 x 0.2 over the full height
        let c = m.add_column(&col(l0, l1, t, (3.0, 0.0))).unwrap();
        let after: f64 = wall_vol(&m, w);
        near(after, 3.6 - 0.4 * 0.2 * 3.0, "wall wraps column");
        let q = m.column_quantities(c).unwrap();
        near(q.volume, 0.16 * 3.0, "column");
        near(q.surface, 1.6 * 3.0 + 0.32, "column surface");
        near(q.length, 3.0, "column length");
        m.assert_integrity();
        m.undo().unwrap();
        let back: f64 = wall_vol(&m, w);
        near(back, 3.6, "undo");
        m.assert_integrity();
    }

    /// Wall 6 x 3 m of 0.2 + 0.1, column 0.4 x 0.4 on its axis: 0.4 * 0.3 = 0.12 m2 of plan inside a
    /// tier of 0.3 and 0.06 m2 inside one of 0.15. Tiers of 1 m and 2 m hold 1.8 and 3.6 m3 before it.
    #[test]
    fn a_column_comes_off_the_tiers_of_a_stacked_wall() {
        // `upper`: None - no stack, else the thickness of the upper tier; `top`: of the column
        let run = |upper: Option<f64>, top: f64, column_first: bool, join: Option<bool>| -> Vec<f64> {
            let (mut m, l0, l1) = setup();
            let layer = |material: &str, thickness| LayerSpec { material: material.into(), thickness };
            let t = m.add_wall_type("W300", &[layer("Brick", 0.2), layer("Insulation", 0.1)]).unwrap();
            let spec = WallSpec {
                a: (0.0, 0.0),
                b: (6.0, 0.0),
                level: l0,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            };
            let w = m.add_wall(&spec).unwrap();
            let ct = m.add_catalog_member_type("R 400x400").unwrap();
            let at = ColumnSpec { top_offset: top - 3.0, ..col(l0, l1, ct, (3.0, 0.0)) };
            let early = column_first.then(|| m.add_column(&at).unwrap());
            if let Some(x) = upper {
                let u = if x == 0.3 { t } else { m.add_wall_type("Thin", &[layer("Brick", x)]).unwrap() };
                let s = m.add_stack_type("S", &[(t, Some(1.0), 0.0), (u, None, 0.0)]).unwrap();
                m.set_wall_stack(w, Some(s)).unwrap();
            }
            let c = early.unwrap_or_else(|| m.add_column(&at).unwrap());
            match join {
                Some(true) => m.join_geometry(("col", c), ("wall", w)).unwrap(),
                Some(false) => m.cut_geometry(("wall", w), ("col", c)).unwrap(),
                None => {}
            }
            let rows = |m: &Model| -> Vec<f64> {
                let mut st = m.sql().prepare("SELECT volume FROM wall_qty WHERE wall=?1 ORDER BY pos").unwrap();
                let v = st.query_map([w], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
                v
            };
            let v = rows(&m);
            crate::regen::full(&m.db).unwrap();
            for (a, b) in v.iter().zip(rows(&m)) {
                near(*a, b, "edited and measured in full");
            }
            m.assert_integrity();
            v
        };
        let same = |got: Vec<f64>, want: [f64; 2], what: &str| {
            assert_eq!(got.len(), 2, "{what}: {got:?}");
            near(got[0], want[0], what);
            near(got[1], want[1], what);
        };
        for first in [false, true] {
            same(run(None, 3.0, first, None), [3.6 - 0.24, 1.8 - 0.12], "plain layers");
            same(run(Some(0.3), 3.0, first, None), [1.8 - 0.12, 3.6 - 0.24], "tiers of one type");
            same(run(Some(0.15), 3.0, first, None), [1.8 - 0.12, 1.8 - 0.12], "a thin upper tier");
            same(run(Some(0.3), 1.0, first, None), [1.8 - 0.12, 3.6], "a column of the lower tier only");
            // thicker than the drawn wall: 0.16 of the column, not 0.4 * 0.6
            same(run(Some(0.6), 3.0, first, None), [1.8 - 0.12, 7.2 - 0.32], "a thick upper tier");
            same(run(Some(0.3), 3.0, first, Some(true)), [1.8 - 0.12, 3.6 - 0.24], "joined");
            same(run(Some(0.3), 3.0, first, Some(false)), [1.8, 3.6], "the wall cuts the column");
        }
    }

    #[test]
    fn i_beam_between_columns_trimmed_and_cut_by_slab() {
        let (mut m, l0, l1) = setup();
        let ct = m.add_catalog_member_type("HEB 300").unwrap();
        let bt = m.add_catalog_member_type("IPE 300").unwrap();
        // 90 degree rotation: flanges across the beam, column face at +-0.15
        let c = ColumnSpec {
            rotation: std::f64::consts::FRAC_PI_2,
            ..col(l0, l1, ct, (0.0, 0.0))
        };
        m.add_column(&c).unwrap();
        m.add_column(&ColumnSpec {
            at: (6.0, 0.0),
            ..c
        })
        .unwrap();
        let b = m
            .add_beam(&beam(l1, bt, (0.0, 0.0, 0.0), (6.0, 0.0, 0.0)))
            .unwrap();
        let q = m.beam_quantities(b).unwrap();
        let a = 2.0 * 0.15 * 0.0107 + (0.3 - 2.0 * 0.0107) * 0.0071;
        // the steel has four root fillets of 15 mm, its outline has none
        let steel = a + (4.0 - std::f64::consts::PI) * 0.015 * 0.015;
        near(q.length, 5.7, "clear span");
        near(q.volume, steel * 5.7, "beam volume");
        near(q.cut, 0.0, "no cut");
        // 0.2 slab over the beam: beam top = slab top, so a flange + part of the web is within the slab
        let st = m
            .add_slab_type(
                "S200",
                &[LayerSpec {
                    material: "Concrete".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        m.add_slab(&SlabSpec {
            level: l1,
            slab_type: st,
            offset: 0.0,
            outer: vec![(-1.0, -3.0), (7.0, -3.0), (7.0, 3.0), (-1.0, 3.0)],
            holes: vec![],
        })
        .unwrap();
        let q = m.beam_quantities(b).unwrap();
        let band = 0.15 * 0.0107 + (0.2 - 0.0107) * 0.0071;
        near(q.cut, band * 5.7, "slab cuts beam");
        near(q.volume, (steel - band) * 5.7, "net");
        // structural columns (up to 3.0) cut the 2.8...3.0 slab: 2 x (HEB 300 section x 0.2)
        let heb = 2.0 * 0.3 * 0.019 + (0.3 - 0.038) * 0.011;
        let sq = m.slab_quantities(1).unwrap();
        near(
            sq[0].volume,
            48.0 * 0.2 - 2.0 * heb * 0.2,
            "columns cut slab",
        );
        m.assert_integrity();
    }

    /// Ends at different heights: the length runs along the slope, after a change of one end too.
    #[test]
    fn a_sloped_beam_is_as_long_as_its_axis() {
        let (mut m, l0, _) = setup();
        let rt = m.add_member_type("R", &Shape::Rect { b: 0.2, h: 0.4 }, "Timber").unwrap();
        let mut s = beam(l0, rt, (0.0, 0.0, 3.0), (4.0, 0.0, 6.0));
        let id = m.add_beam(&s).unwrap();
        let q = m.beam_quantities(id).unwrap();
        near(q.length, 5.0, "4 along, 3 up");
        near(q.volume, 0.08 * 5.0, "volume along the slope");
        s.b = (12.0, 0.0, 8.0);
        m.update_beam(id, &s).unwrap();
        near(m.beam_quantities(id).unwrap().length, 13.0, "12 along, 5 up");
        m.undo().unwrap();
        near(m.beam_quantities(id).unwrap().length, 5.0, "undo");
        s.b = (4.0, 0.0, 3.0);
        m.update_beam(id, &s).unwrap();
        near(m.beam_quantities(id).unwrap().length, 4.0, "level again");
    }

    #[test]
    fn beams_miter_butt_and_cope() {
        let (mut m, l0, _) = setup();
        let rt = m
            .add_member_type("R", &Shape::Rect { b: 0.2, h: 0.4 }, "Timber")
            .unwrap();
        let a = m
            .add_beam(&beam(l0, rt, (0.0, 0.0, 3.0), (4.0, 0.0, 3.0)))
            .unwrap();
        let b = m
            .add_beam(&beam(l0, rt, (4.0, 0.0, 3.0), (4.0, 3.0, 3.0)))
            .unwrap();
        near(m.beam_quantities(a).unwrap().volume, 0.08 * 4.0, "miter a");
        near(m.beam_quantities(b).unwrap().volume, 0.08 * 3.0, "miter b");
        let mut s = m.beam(a).unwrap();
        s.join_end = BeamJoin::Butt;
        m.update_beam(a, &s).unwrap();
        // a runs to the face of b (x = 3.9), b is extended by 0.1
        near(m.beam_quantities(a).unwrap().length, 3.9, "butt a");
        near(m.beam_quantities(b).unwrap().length, 3.1, "extended b");
        m.undo().unwrap();
        near(m.beam_quantities(a).unwrap().length, 4.0, "undo");
        // T: an IPE 200 beam abuts an IPE 300 at mid-span, notched to the web
        let main = m.add_catalog_member_type("IPE 300").unwrap();
        let sec = m.add_catalog_member_type("IPE 200").unwrap();
        m.add_beam(&beam(l0, main, (10.0, 0.0, 3.0), (10.0, 6.0, 3.0)))
            .unwrap();
        let mut t = beam(l0, sec, (14.0, 3.0, 3.0), (10.0, 3.0, 3.0));
        let butt = m.add_beam(&t).unwrap();
        near(
            m.beam_quantities(butt).unwrap().length,
            4.0 - 0.075,
            "butt to flange",
        );
        t.join_end = BeamJoin::Cope;
        m.update_beam(butt, &t).unwrap();
        let q = m.beam_quantities(butt).unwrap();
        near(q.length, 4.0 - 0.00355, "cope to web");
        // cut: (0.075 - 0.00355) x (IPE 200 area outside the clearance 0.3 - 2*0.0107 of the main beam)
        let a200 = ddc_geom::steel::rolled::find("IPE 200").unwrap().props.area;
        // IPE 200 top at 3.0, main beam clearance: 2.7107...2.9893, so outside: the top 0.0107 of the flange
        let out = 0.1 * 0.0085 + 0.0056 * (0.0107 - 0.0085);
        near(q.cut, (0.075 - 0.00355) * out, "cope cut");
        near(q.volume, a200 * q.length - q.cut, "cope net");
        m.assert_integrity();
    }

    /// Drawing asks for the members one by one.
    #[test]
    fn member_meshes_one_by_one_share_one_assembly() {
        let (mut m, l0, l1) = setup();
        let t = m.add_member_type("D", &Shape::Rect { b: 0.4, h: 0.4 }, "Concrete").unwrap();
        let specs: Vec<ColumnSpec> = (0..20).map(|i| col(l0, l1, t, (f64::from(i) * 3.0, 0.0))).collect();
        let ids = m.add_columns(&specs).unwrap();
        let all: HashMap<i64, Mesh> = m.member_meshes().unwrap().into_iter().map(|x| (x.1, x.3)).collect();
        BUILDS.set(0);
        for id in &ids {
            let one = m.member_mesh("column", *id).unwrap();
            assert_eq!((&one.positions, &one.triangles), (&all[id].positions, &all[id].triangles));
        }
        assert!(BUILDS.get() <= 1, "{} assemblies for {} members", BUILDS.get(), ids.len());

        let mut s = specs[0].clone();
        s.at = (0.0, 7.0);
        m.update_column(ids[0], &s).unwrap();
        let moved = m.member_mesh("column", ids[0]).unwrap();
        assert!(moved.positions.iter().all(|p| p.y > 6.0), "an edit reaches the mesh");
        m.undo().unwrap();
        assert!(m.member_mesh("column", ids[0]).unwrap().positions.iter().all(|p| p.y < 1.0), "undo reaches it too");
    }

    #[test]
    fn slanted_column_and_schema_13() {
        let (mut m, l0, l1) = setup();
        assert_eq!(m.schema_version().unwrap(), crate::schema::VERSION);
        let t = m
            .add_member_type("D", &Shape::Circle { d: 0.4 }, "Concrete")
            .unwrap();
        let mut s = col(l0, l1, t, (0.0, 0.0));
        s.top_at = Some((4.0, 0.0)); // 3-4-5 axis
        s.top_offset = 0.0;
        let id = m.add_column(&s).unwrap();
        let q = m.column_quantities(id).unwrap();
        near(
            q.volume,
            std::f64::consts::PI * 0.04 * 5.0,
            "slanted volume",
        );
        assert!(m.member_mesh("column", id).unwrap().is_watertight());
        assert!(m
            .add_column(&ColumnSpec {
                top_offset: -3.0,
                ..s.clone()
            })
            .is_err());
        assert!(m.delete_member_type(t).is_err());
        m.delete_column(id).unwrap();
        m.delete_member_type(t).unwrap();
        m.undo().unwrap();
        m.undo().unwrap();
        near(m.column_quantities(id).unwrap().length, 5.0, "restored");
        m.assert_integrity();
    }

    #[test]
    fn bulk_edits_members_one_undo() {
        use crate::Edit;
        let (mut m, l0, l1) = setup();
        let t = m.add_catalog_member_type("R 300x500").unwrap();
        let c = m.add_column(&col(l0, l1, t, (0.0, 0.0))).unwrap();
        let mut s = m.column(c).unwrap();
        s.top_offset = 1.0;
        m.apply_edits(&[
            Edit::Column { id: c, spec: s },
            Edit::NewColumn(col(l0, l1, t, (5.0, 0.0))),
            Edit::NewBeam(beam(l1, t, (0.0, 0.0, 0.0), (5.0, 0.0, 0.0))),
        ])
        .unwrap();
        near(m.column_quantities(c).unwrap().length, 4.0, "edited");
        assert_eq!(
            m.sql()
                .query_row("SELECT count(*) FROM beam", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        m.assert_integrity();
        m.undo().unwrap();
        near(m.column_quantities(c).unwrap().length, 3.0, "undo bulk");
        assert_eq!(
            m.sql()
                .query_row("SELECT count(*) FROM col", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        m.assert_integrity();
    }

    #[test]
    #[ignore]
    fn bench_10k_members_build() {
        let (mut m, l0, l1) = setup();
        let t = m.add_catalog_member_type("HEA 200").unwrap();
        let cs: Vec<ColumnSpec> = (0..5000)
            .map(|i| col(l0, l1, t, ((i % 100) as f64 * 6.0, (i / 100) as f64 * 6.0)))
            .collect();
        let bs: Vec<BeamSpec> = (0..5000)
            .map(|i| {
                let (x, y) = ((i % 100) as f64 * 6.0, (i / 100) as f64 * 6.0);
                beam(l1, t, (x, y, 0.0), (x + 6.0, y, 0.0))
            })
            .collect();
        let t0 = web_time::Instant::now();
        m.add_columns(&cs).unwrap();
        m.add_beams(&bs).unwrap();
        let dt = t0.elapsed();
        eprintln!("10k members via model: {dt:?}");
    }
}
