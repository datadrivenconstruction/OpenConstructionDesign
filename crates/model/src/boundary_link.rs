// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Boundary edges linked to walls: an outline edge of a slab, roof, ceiling or shaft picked
//! from a wall face or axis keeps a link and is re-derived whenever its wall moves.
//! Table (created by name, no schema step): `boundary_link(host_kind, host, edge, wall, face,
//! offset, state)`; `edge` is the curve index in the host sketch, `state` 0 linked, 1 source
//! wall deleted (shown as a warning until accepted or re-picked), 2 cannot follow (arc wall,
//! or the followed outline would be invalid). The rebuild runs inside the operation that
//! changed the walls, so the host follows in the same undo step. Rooms are bounded by walls
//! directly and follow without links.

use std::collections::{BTreeSet, HashMap, HashSet};

use ddc_geom::math::{v2, V2};
use ddc_geom::sketch::{Sketch, SketchCurve};
use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension};

use crate::changes::Touch;
use crate::ops::Inv;
use crate::sketch::{parse_sketch, sketch_text, SketchHost};
use crate::{Error, Model};

pub(crate) const DDL: &str = "CREATE TABLE IF NOT EXISTS boundary_link(host_kind TEXT NOT NULL, \
    host INTEGER NOT NULL, edge INTEGER NOT NULL, wall INTEGER NOT NULL, face TEXT NOT NULL, \
    offset REAL NOT NULL, state INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(host_kind, host, edge));";

/// Idempotent, by table name.
pub(crate) fn ensure(db: &Connection) -> Result<(), Error> {
    db.execute_batch(DDL)?;
    Ok(())
}

/// Distance at which a point lies on a line or two vertices coincide.
const TOL: f64 = 1e-6;

/// Hosts that carry linked edges: sketch kind, vertex table, owner column, ring column.
const HOSTS: &[HostRow] = &[
    ("slab", "slab_vertex", "slab", "ring"),
    ("roof", "roof_vertex", "roof", "0"),
    ("ceiling", "ceiling_vertex", "ceiling", "ring"),
    ("shaft", "shaft_vertex", "shaft", "0"),
];

type HostRow = (&'static str, &'static str, &'static str, &'static str);

fn host_of(kind: &str) -> Option<&'static HostRow> {
    HOSTS.iter().find(|h| h.0 == kind)
}

/// Which line of the wall the edge follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkFace {
    Axis,
    /// Face left of the wall direction start -> end.
    Left,
    Right,
}

impl LinkFace {
    pub fn key(self) -> &'static str {
        match self {
            LinkFace::Axis => "axis",
            LinkFace::Left => "left",
            LinkFace::Right => "right",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "axis" => Some(LinkFace::Axis),
            "left" => Some(LinkFace::Left),
            "right" => Some(LinkFace::Right),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    Linked,
    /// The source wall was deleted: the edge keeps its last place and is shown as a warning.
    SourceLost,
    /// The edge cannot follow (arc wall, no thickness for a face, invalid outline).
    Blocked,
    /// The outline was edited off the wall: the edge stays where it was put and no longer follows.
    Released,
}

impl LinkState {
    fn code(self) -> i64 {
        match self {
            LinkState::Linked => 0,
            LinkState::SourceLost => 1,
            LinkState::Blocked => 2,
            LinkState::Released => 3,
        }
    }
    fn from_code(c: i64) -> Self {
        match c {
            1 => LinkState::SourceLost,
            2 => LinkState::Blocked,
            3 => LinkState::Released,
            _ => LinkState::Linked,
        }
    }
}

/// What an operation did to an edge and its wall, as [`seen`] and [`refresh`] find it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    /// The edge lies on the line of its wall.
    OnWall,
    /// The wall has no straight line to follow.
    NoLine,
    /// The outline cannot take the edge to its wall.
    Refused,
    WallGone,
    /// The floor or its edge was moved by hand and the wall was not moved with it.
    MovedOff,
}

/// The one table of link states; every pass that writes a state takes it from here.
///
/// | event    | Linked     | Blocked    | SourceLost | Released |
/// |----------|------------|------------|------------|----------|
/// | OnWall   | Linked     | Linked     | Linked     | Released |
/// | NoLine   | Blocked    | Blocked    | Blocked    | Released |
/// | Refused  | Blocked    | Blocked    | Blocked    | Released |
/// | WallGone | SourceLost | SourceLost | SourceLost | Released |
/// | MovedOff | Released   | Released   | Released   | Released |
///
/// Only an edge moved by hand is released, and only a new pick links it again.
fn next(state: LinkState, event: Event) -> LinkState {
    match (state, event) {
        (LinkState::Released, _) | (_, Event::MovedOff) => LinkState::Released,
        (_, Event::WallGone) => LinkState::SourceLost,
        (_, Event::NoLine | Event::Refused) => LinkState::Blocked,
        (_, Event::OnWall) => LinkState::Linked,
    }
}

/// Edge `edge` of the host sketch lies on `face` of `wall`, shifted by `offset` to the left of
/// the wall direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeLink {
    pub edge: usize,
    pub wall: i64,
    pub face: LinkFace,
    pub offset: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkedEdge {
    pub link: EdgeLink,
    pub state: LinkState,
}

/// Where a wall puts its linked edge.
enum Src {
    Gone,
    Bad,
    Line(V2, V2),
}

/// Line (point, unit direction start -> end) of `face` of a straight wall plus `offset`.
fn wall_line(db: &Connection, wall: i64, face: LinkFace, offset: f64) -> Result<Src, Error> {
    type Row = (f64, f64, f64, f64, f64, Option<f64>, i64);
    let row: Option<Row> = db
        .query_row(
            "SELECT ax, ay, bx, by, COALESCE(bulge, 0), offset0, wtype FROM wall WHERE id=?1",
            [wall],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )
        .optional()?;
    let Some((ax, ay, bx, by, bulge, off0, wtype)) = row else {
        return Ok(Src::Gone);
    };
    let (a, d) = (v2(ax, ay), v2(bx - ax, by - ay));
    let l = d.len();
    if bulge != 0.0 || l < TOL {
        return Ok(Src::Bad);
    }
    let u = d * (1.0 / l);
    let n = v2(-u.y, u.x);
    let t: f64 = db.query_row(
        "SELECT COALESCE(SUM(thickness), 0) FROM wall_type_layer WHERE wtype=?1",
        [wtype],
        |r| r.get(0),
    )?;
    let left = off0.unwrap_or(t / 2.0);
    let s = match face {
        LinkFace::Axis => 0.0,
        _ if t <= 0.0 => return Ok(Src::Bad),
        LinkFace::Left => left,
        LinkFace::Right => left - t,
    };
    Ok(Src::Line(a + n * (s + offset), u))
}

fn on_line(p: V2, (o, u): (V2, V2)) -> bool {
    (p - o).cross(u).abs() <= TOL
}

fn project(p: V2, (o, u): (V2, V2)) -> V2 {
    o + u * (p - o).dot(u)
}

fn meet((p1, d1): (V2, V2), (p2, d2): (V2, V2)) -> Option<V2> {
    let den = d1.cross(d2);
    (den.abs() > 1e-9).then(|| p1 + d1 * ((p2 - p1).cross(d2) / den))
}

/// Re-derives an outline: a linked edge lies on its line (`lines[i]`), a vertex it shares with
/// another straight edge is the intersection of both lines, free edges keep their own line.
/// `None`: not drawable (a moved corner meets a curve, or an edge would vanish or flip).
pub fn rebuild(sk: &Sketch, lines: &[Option<(V2, V2)>]) -> Option<Sketch> {
    let n = sk.curves.len();
    let linked = |i: usize| {
        matches!(sk.curves[i], SketchCurve::Line { .. })
            && lines.get(i).copied().flatten().is_some()
    };
    let own: Vec<Option<(V2, V2)>> = (0..n)
        .map(|i| match sk.curves[i] {
            SketchCurve::Line { a, b } => lines.get(i).copied().flatten().or_else(|| {
                let d = b - a;
                let l = d.len();
                (l > 0.0).then(|| (a, d * (1.0 / l)))
            }),
            _ => None,
        })
        .collect();
    let neighbour = |i: usize, p: V2| {
        (0..n).find(|&j| {
            let c = &sk.curves[j];
            j != i && ((c.start() - p).len() < TOL || (c.end() - p).len() < TOL)
        })
    };
    let vertex = |i: usize, p: V2| -> Option<V2> {
        let j = neighbour(i, p);
        let jl = j.is_some_and(|j| linked(j));
        if !linked(i) && !jl {
            return Some(p);
        }
        let li = own[i]?;
        match j.and_then(|j| own[j].map(|lj| (j, lj))) {
            Some((j, lj)) => match meet(li, lj) {
                Some(q) => Some(q),
                None => {
                    // collinear corner: stays where it was, on the linked line
                    let (on, other) = if linked(i) || !linked(j) { (li, lj) } else { (lj, li) };
                    let q = project(p, on);
                    // two linked edges, or a corner that was not straight, have no common point now
                    let bent = |c: &SketchCurve, d: &SketchCurve| {
                        let (u, v) = (c.end() - c.start(), d.end() - d.start());
                        u.cross(v).abs() > 1e-9 * u.len() * v.len()
                    };
                    let apart = !on_line(q, other) && (linked(i) && linked(j) || bent(&sk.curves[i], &sk.curves[j]));
                    (!apart).then_some(q)
                }
            },
            None => {
                let q = project(p, li);
                ((q - p).len() <= TOL).then_some(p)
            }
        }
    };
    let mut out = sk.clone();
    for i in 0..n {
        let SketchCurve::Line { a, b } = sk.curves[i] else {
            continue;
        };
        let (na, nb) = (vertex(i, a)?, vertex(i, b)?);
        if (nb - na).dot(b - a) <= 0.0 || (nb - na).len() < 1e-3 {
            return None;
        }
        out.curves[i] = SketchCurve::Line { a: na, b: nb };
    }
    Some(out)
}

fn load(db: &Connection, kind: &str, id: i64) -> Result<Vec<LinkedEdge>, Error> {
    let mut st = db.prepare_cached(
        "SELECT edge, wall, face, offset, state FROM boundary_link \
         WHERE host_kind=?1 AND host=?2 ORDER BY edge",
    )?;
    let rows = st.query_map(params![kind, id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, f64>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    let mut out = vec![];
    for r in rows {
        let (edge, wall, face, offset, state) = r?;
        out.push(LinkedEdge {
            link: EdgeLink {
                edge: edge.max(0) as usize,
                wall,
                face: LinkFace::parse(&face).unwrap_or(LinkFace::Axis),
                offset,
            },
            state: LinkState::from_code(state),
        });
    }
    Ok(out)
}

/// Undo re-inserts every link row of the host after removing what the operation left.
fn snapshot(db: &Connection, inv: Inv, kind: &str, id: i64) -> Result<Inv, Error> {
    let mut inv = inv.sql(
        "DELETE FROM boundary_link WHERE host_kind=?1 AND host=?2",
        vec![kind.to_string().into(), id.into()],
    );
    for e in load(db, kind, id)? {
        inv = inv.sql(INSERT, row(kind, id, &e));
    }
    Ok(inv)
}

const INSERT: &str = "INSERT OR REPLACE INTO boundary_link(host_kind, host, edge, wall, face, \
    offset, state) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";

fn row(kind: &str, id: i64, e: &LinkedEdge) -> Vec<Value> {
    vec![
        kind.to_string().into(),
        id.into(),
        (e.link.edge as i64).into(),
        e.link.wall.into(),
        e.link.face.key().to_string().into(),
        e.link.offset.into(),
        e.state.code().into(),
    ]
}

fn write_links(db: &Connection, kind: &str, id: i64, es: &[LinkedEdge]) -> Result<(), Error> {
    db.execute(
        "DELETE FROM boundary_link WHERE host_kind=?1 AND host=?2",
        params![kind, id],
    )?;
    for e in es {
        db.execute(INSERT, rusqlite::params_from_iter(row(kind, id, e)))?;
    }
    Ok(())
}

/// The host's sketch; a host linked without one (drawn along walls) reads as its outline now, so
/// vertex edits and moves of the host are never undone by an older copy.
fn sketch_text_of(db: &Connection, kind: &str, id: i64) -> Result<Option<String>, Error> {
    if let Some(t) = stored_sketch(db, kind, id)? {
        return Ok(Some(t));
    }
    if load(db, kind, id)?.is_empty() {
        return Ok(None);
    }
    Ok(Some(sketch_text(&outline_sketch(db, kind, id)?)))
}

fn outline_sketch(db: &Connection, kind: &str, id: i64) -> Result<Sketch, Error> {
    let Some(&(_, table, owner, ring)) = host_of(kind) else { return Ok(Sketch { curves: vec![] }) };
    let pts: Vec<(i64, V2)> = {
        let mut st = db.prepare(&format!("SELECT {ring}, x, y FROM {table} WHERE {owner}=?1 ORDER BY 1, idx"))?;
        let v = st.query_map([id], |r| Ok((r.get(0)?, v2(r.get(1)?, r.get(2)?))))?.collect::<Result<_, _>>()?;
        v
    };
    let mut curves = vec![];
    for r in pts.chunk_by(|a, b| a.0 == b.0) {
        curves.extend((0..r.len()).map(|k| SketchCurve::Line { a: r[k].1, b: r[(k + 1) % r.len()].1 }));
    }
    Ok(Sketch { curves })
}

fn stored_sketch(db: &Connection, kind: &str, id: i64) -> Result<Option<String>, Error> {
    Ok(db
        .query_row(
            "SELECT data FROM sketch WHERE host_kind=?1 AND host=?2",
            params![kind, id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Writes the moved outline: sketch curves and the host vertices at the moved corners.
/// `false`: nothing written, the new outline is not valid for the host.
fn write_outline(
    db: &Connection,
    inv: &mut Inv,
    kind: &str,
    id: i64,
    old: &Sketch,
    new: &Sketch,
) -> Result<bool, Error> {
    let mut moves: Vec<(V2, V2)> = vec![];
    for (o, n) in old.curves.iter().zip(&new.curves) {
        for (p, q) in [(o.start(), n.start()), (o.end(), n.end())] {
            if (p - q).len() > 1e-12 && !moves.iter().any(|m| (m.0 - p).len() < TOL) {
                moves.push((p, q));
            }
        }
    }
    if moves.is_empty() {
        return Ok(true);
    }
    if new.validate().is_err() {
        return Ok(false);
    }
    let Some(&(_, table, owner, ring)) = host_of(kind) else {
        return Ok(false);
    };
    let extrusion = kind == "roof"
        && db
            .query_row("SELECT kind FROM roof WHERE id=?1", [id], |r| r.get::<_, String>(0))
            .optional()?
            .is_some_and(|k| k == "extrusion");
    // new corners in memory first: an invalid ring writes nothing
    let mut rows: Vec<(i64, i64, V2)> = vec![];
    let mut was: Vec<V2> = vec![];
    if !extrusion {
        let mut st = db.prepare(&format!(
            "SELECT rowid, {ring}, x, y FROM {table} WHERE {owner}=?1 ORDER BY {ring}, idx"
        ))?;
        let it = st.query_map([id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, v2(r.get(2)?, r.get(3)?)))
        })?;
        for r in it {
            let (rid, k, p) = r?;
            was.push(p);
            let q = moves
                .iter()
                .find(|m| (m.0 - p).len() < TOL)
                .map_or(p, |m| m.1);
            rows.push((rid, k, q));
        }
        let mut rings: Vec<Vec<(f64, f64)>> = vec![];
        let mut old: Vec<Vec<(f64, f64)>> = vec![];
        let mut last = None;
        for (&(_, k, q), p) in rows.iter().zip(&was) {
            if last != Some(k) {
                rings.push(vec![]);
                old.push(vec![]);
                last = Some(k);
            }
            if let (Some(r), Some(o)) = (rings.last_mut(), old.last_mut()) {
                r.push((q.x, q.y));
                o.push((p.x, p.y));
            }
        }
        if let Some((outer, holes)) = rings.split_first() {
            // a spike saved in the host follows its walls; a new one is refused
            if crate::slabs::profile_keeping(outer, holes, &old).is_err() {
                return Ok(false);
            }
        }
    }
    if stored_sketch(db, kind, id)?.is_some() {
        *inv = std::mem::take(inv).sql(
            "INSERT OR REPLACE INTO sketch(host_kind, host, data) VALUES (?1, ?2, ?3)",
            vec![kind.to_string().into(), id.into(), sketch_text(old).into()],
        );
    }
    *inv = std::mem::take(inv).restore(db, table, owner, id)?;
    db.execute(
        "UPDATE sketch SET data=?3 WHERE host_kind=?1 AND host=?2",
        params![kind, id, sketch_text(new)],
    )?;
    for (rid, _, q) in rows {
        db.execute(
            &format!("UPDATE {table} SET x=?2, y=?3 WHERE rowid=?1"),
            params![rid, q.x, q.y],
        )?;
    }
    Ok(true)
}

/// Re-derives the linked edges of one host and records state changes; its inverse goes in
/// front of `inv` (newest first).
fn refresh(db: &Connection, inv: Inv, kind: &str, id: i64) -> Result<Inv, Error> {
    let mut mine = Inv::default();
    let Some(text) = sketch_text_of(db, kind, id)? else {
        return Ok(inv);
    };
    let sk = parse_sketch(&text)?;
    let links = load(db, kind, id)?;
    if links.is_empty() {
        return Ok(inv);
    }
    let mut lines: Vec<Option<(V2, V2)>> = vec![None; sk.curves.len()];
    let mut events = vec![];
    for e in &links {
        let l = e.link;
        if e.state == LinkState::Released {
            events.push(Event::OnWall);
            continue;
        }
        let line_edge = matches!(sk.curves.get(l.edge), Some(SketchCurve::Line { .. }));
        events.push(match wall_line(db, l.wall, l.face, l.offset)? {
            Src::Gone => Event::WallGone,
            Src::Line(p, u) if line_edge => {
                lines[l.edge] = Some((p, u));
                Event::OnWall
            }
            _ => Event::NoLine,
        });
    }
    let ok = match rebuild(&sk, &lines) {
        Some(new) => write_outline(db, &mut mine, kind, id, &sk, &new)?,
        None => false,
    };
    for (e, event) in links.iter().zip(events) {
        let st = next(e.state, if !ok && event == Event::OnWall { Event::Refused } else { event });
        if st != e.state {
            mine = mine.sql(
                "UPDATE boundary_link SET state=?4 WHERE host_kind=?1 AND host=?2 AND edge=?3",
                vec![
                    kind.to_string().into(),
                    id.into(),
                    (e.link.edge as i64).into(),
                    e.state.code().into(),
                ],
            );
            db.execute(
                "UPDATE boundary_link SET state=?4 WHERE host_kind=?1 AND host=?2 AND edge=?3",
                params![kind, id, e.link.edge as i64, st.code()],
            )?;
        }
    }
    Ok(mine.then(inv))
}

fn on(c: Option<&SketchCurve>, line: (V2, V2)) -> bool {
    matches!(c, Some(&SketchCurve::Line { a, b }) if on_line(a, line) && on_line(b, line))
}

/// A straight curve runs along some of the first `l` metres of `line`, where its wall stands.
fn beside(c: Option<&SketchCurve>, (o, u): (V2, V2), l: f64) -> bool {
    let Some(&SketchCurve::Line { a, b }) = c else { return false };
    let (x, y) = ((a - o).dot(u), (b - o).dot(u));
    x.max(y).min(l) - x.min(y).max(0.0) > TOL
}

/// Tables that say which hosts an operation edited itself.
pub(crate) const WATCH: [&str; 4] = ["slab_vertex", "ceiling_vertex", "shaft_vertex", "sketch"];

/// Operations that write no outline of a floor, a ceiling or a shaft, by the start of their name:
/// nothing is read before them. An operation not named here is looked at.
const NO_OUTLINE: [&str; 13] = [
    "anno_", "tag_", "draw_", "drawq_", "sheet_", "view_", "viewport_", "load_", "elec_", "mep_", "hvac_", "rebar_", "wall_opening",
];

/// An outline as an operation found it, with its links.
struct Found {
    sk: Sketch,
    links: Vec<LinkedEdge>,
}

/// What an operation found: the outlines of the hosts with edges that do not follow, and the
/// axis ends of every linked wall.
#[derive(Default)]
pub(crate) struct Before {
    outlines: Vec<(String, i64, Found)>,
    walls: HashMap<i64, (V2, V2)>,
    /// Not looked at, see [`NO_OUTLINE`].
    skipped: bool,
    /// «Done» of sketch mode: [`on_finish`] has found the links again.
    done: bool,
}

/// What an operation wrote, and what it found.
pub(crate) struct Edits {
    pub rows: HashMap<String, HashSet<i64>>,
    pub before: Before,
}

impl Edits {
    fn wrote_sketch(&self, db: &Connection, kind: &str, id: i64) -> Result<bool, Error> {
        let Some(rows) = self.rows.get("sketch") else { return Ok(false) };
        let sql = "SELECT rowid FROM sketch WHERE host_kind=?1 AND host=?2";
        let row: Option<i64> = db.query_row(sql, params![kind, id], |r| r.get(0)).optional()?;
        Ok(row.is_some_and(|r| rows.contains(&r)))
    }

    /// Hosts whose own vertices were written, or their sketch alone: a floor mirrored onto itself
    /// has the vertices of before, but its edges are numbered anew.
    fn hosts(&self, db: &Connection) -> Result<BTreeSet<(&'static str, i64)>, Error> {
        let mut out = BTreeSet::new();
        for r in self.rows.get("sketch").into_iter().flatten() {
            let sql = "SELECT host_kind, host FROM sketch WHERE rowid=?1";
            let host: Option<(String, i64)> = db.query_row(sql, [r], |x| Ok((x.get(0)?, x.get(1)?))).optional()?;
            let Some((kind, h)) = host else { continue };
            if let Some(k) = ["slab", "ceiling", "shaft"].into_iter().find(|k| *k == kind) {
                out.insert((k, h));
            }
        }
        for &(kind, table, owner, _) in HOSTS {
            let Some(rows) = self.rows.get(table) else { continue };
            let mut st = db.prepare_cached(&format!("SELECT {owner} FROM {table} WHERE rowid=?1"))?;
            for r in rows {
                if let Some(h) = st.query_row([r], |x| x.get(0)).optional()? {
                    out.insert((kind, h));
                }
            }
        }
        Ok(out)
    }
}

/// Outlines of hosts with edges that do not follow (an arc wall, a deleted one, a blocked
/// outline, a released edge) and the axes of linked walls. «Done» of sketch mode finds them itself, see [`on_finish`].
pub(crate) fn before_op(db: &Connection, op: &str) -> Result<Before, Error> {
    let mut out = Before::default();
    if op.ends_with("_sketch") {
        out.done = true;
        return Ok(out);
    }
    if NO_OUTLINE.iter().any(|k| op.starts_with(k)) {
        out.skipped = true;
        return Ok(out);
    }
    let mut st = db.prepare_cached("SELECT id, ax, ay, bx, by FROM wall WHERE id IN (SELECT wall FROM boundary_link)")?;
    out.walls = st
        .query_map([], |r| Ok((r.get(0)?, (v2(r.get(1)?, r.get(2)?), v2(r.get(3)?, r.get(4)?)))))?
        .collect::<Result<_, _>>()?;
    let mut st = db.prepare_cached("SELECT DISTINCT host_kind, host FROM boundary_link WHERE state<>0 ORDER BY host_kind, host")?;
    let hosts: Vec<(String, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    for (kind, id) in hosts {
        // an unreadable sketch must not refuse an operation that may have nothing to do with it
        if let Ok(sk) = outline_of(db, &kind, id) {
            let links = load(db, &kind, id)?;
            out.outlines.push((kind, id, Found { sk, links }));
        }
    }
    Ok(out)
}

fn wall_ends(db: &Connection, wall: i64) -> Result<Option<(V2, V2)>, Error> {
    let sql = "SELECT ax, ay, bx, by FROM wall WHERE id=?1";
    Ok(db.query_row(sql, [wall], |r| Ok((v2(r.get(0)?, r.get(1)?), v2(r.get(2)?, r.get(3)?)))).optional()?)
}

/// The wall was moved, turned or mirrored itself. An end dragged by a joined wall stays on the
/// line of the wall and leaves the other end where it was.
fn moved_whole(was: (V2, V2), now: (V2, V2)) -> bool {
    let (d, e) = (was.1 - was.0, now.1 - now.0);
    let both = (now.0 - was.0).len() > TOL && (now.1 - was.1).len() > TOL;
    both || d.cross(e).abs() > 1e-9 * d.len() * e.len()
}

/// Where the straight edge `c` is now if it did not move, or if it went with its wall: moved,
/// turned and scaled, or also mirrored (which swaps the ends of the wall).
fn carried(c: &SketchCurve, was: (V2, V2), now: (V2, V2)) -> Vec<SketchCurve> {
    let mut out = vec![c.clone()];
    let &SketchCurve::Line { a, b } = c else { return out };
    let d = was.1 - was.0;
    let n = d.dot(d);
    if n < TOL * TOL {
        return out;
    }
    for (o, e, side) in [(now.0, now.1 - now.0, 1.0), (now.1, now.0 - now.1, -1.0)] {
        let at = |p: V2| {
            let q = p - was.0;
            o + e * (q.dot(d) / n) + v2(-e.y, e.x) * (side * d.cross(q) / n)
        };
        out.push(SketchCurve::Line { a: at(a), b: at(b) });
    }
    out
}

/// The outline the edge numbers of the host's links refer to; empty without links.
pub(crate) fn outline_of(db: &Connection, kind: &str, id: i64) -> Result<Sketch, Error> {
    match sketch_text_of(db, kind, id)? {
        Some(text) => parse_sketch(&text),
        None => Ok(Sketch { curves: vec![] }),
    }
}

/// Length of the straight edge `c` that lies on the straight edge `was`.
fn shared(was: Option<&SketchCurve>, c: Option<&SketchCurve>) -> f64 {
    let (Some(&SketchCurve::Line { a, b }), Some(&SketchCurve::Line { a: p, b: q })) = (was, c) else { return 0.0 };
    let l = (b - a).len();
    if l < TOL {
        return 0.0;
    }
    let line = (a, (b - a) * (1.0 / l));
    if !on_line(p, line) || !on_line(q, line) {
        return 0.0;
    }
    let (x, y) = ((p - a).dot(line.1), (q - a).dot(line.1));
    x.max(y).min(l) - x.min(y).max(0.0)
}

/// What is known of a host while its links are found again: its outline before with the links
/// then (nothing if none was kept), and its outline now.
struct Look<'a> {
    before: Option<(&'a Sketch, &'a [LinkedEdge])>,
    sk: &'a Sketch,
    /// The edges are counted alike in both outlines.
    numbered: bool,
    /// A roof edge has only to lie on the line of its wall, not beside the wall.
    roof: bool,
}

impl Look<'_> {
    /// Number of the edge of `e` now, and whether it still stands to its wall as before. `ends`:
    /// the axis ends of the wall before and now.
    fn track(&self, e: &LinkedEdge, ends: Option<((V2, V2), (V2, V2))>) -> (Option<usize>, bool) {
        let k = e.link.edge;
        let Some((old, links)) = self.before else { return (Some(k), true) };
        // a mirror may have renumbered the edges of a floor without a sketch
        let mut had = links.iter().filter(|o| same_link(&o.link, &e.link)).map(|o| o.link.edge);
        let was = had.clone().find(|&o| o == k).or_else(|| had.next()).unwrap_or(k);
        let same_count = (self.numbered && old.curves.len() == self.sk.curves.len()).then_some(k);
        let Some(c @ &SketchCurve::Line { a, b }) = old.curves.get(was) else { return (same_count, false) };
        // slid along until it is past the end of its wall
        let left = |i: usize| {
            let by = |c, (o, p): (V2, V2)| {
                let l = (p - o).len();
                l > TOL && beside(c, (o, (p - o) * (1.0 / l)), l)
            };
            ends.is_some_and(|(w, n)| by(Some(c), w) && !by(self.sk.curves.get(i), n))
        };
        let places = ends.map_or_else(|| vec![c.clone()], |(w, n)| carried(c, w, n));
        if places.iter().any(|p| shared(Some(p), self.sk.curves.get(k)) > TOL) {
            return (Some(k), !left(k));
        }
        if self.numbered && self.as_drawn(old, was != k) {
            return (Some(k), false);
        }
        // renumbered: another edge in its old place that runs the same way; the opposite side of
        // a floor moved by its own width runs the other way
        let same_way = |i: &usize| {
            matches!(self.sk.curves.get(*i), Some(&SketchCurve::Line { a: p, b: q }) if (q - p).dot(b - a) > 0.0)
        };
        let share = |i: usize| shared(Some(c), self.sk.curves.get(i));
        let there = (0..self.sk.curves.len())
            .filter(|i| same_way(i) && share(*i) > TOL)
            .max_by(|&i, &j| share(i).total_cmp(&share(j)));
        match there {
            Some(i) => (Some(i), !left(i)),
            None => (same_count, false),
        }
    }

    /// The outline was moved, not drawn anew: the edges keep their numbers (or were `turned`
    /// round with their links) and lengths, and are not all back on the corners of before.
    fn as_drawn(&self, old: &Sketch, turned: bool) -> bool {
        let (was, now) = (&old.curves, &self.sk.curves);
        let len = |c: &SketchCurve| (c.end() - c.start()).len();
        was.len() == now.len()
            && (turned || was.iter().zip(now).all(|(o, n)| (len(o) - len(n)).abs() < TOL))
            && !now.iter().all(|n| was.iter().any(|o| (o.start() - n.start()).len() < TOL))
    }

    /// The event for the link `e` and the number its edge has now (`None`: there is no such
    /// edge any more). `was`: the axis ends of the wall before; `taken`: edges that are held by
    /// other links.
    fn seen(
        &self,
        db: &Connection,
        e: &LinkedEdge,
        was: Option<(V2, V2)>,
        taken: &BTreeSet<usize>,
    ) -> Result<(Event, Option<usize>), Error> {
        let src = wall_line(db, e.link.wall, e.link.face, e.link.offset)?;
        let now = wall_ends(db, e.link.wall)?;
        let l = now.map_or(0.0, |(a, b)| (b - a).len());
        let with_wall = was.zip(now).is_some_and(|(w, n)| moved_whole(w, n));
        let k = e.link.edge;
        let stayed = self.before.is_some_and(|(old, _)| shared(old.curves.get(k), self.sk.curves.get(k)) > TOL);
        // beside the wall, not only on its line: a floor moved away along a wall has left it
        let fits = |i: usize| {
            let c = self.sk.curves.get(i);
            !taken.contains(&i)
                && matches!(src, Src::Line(p, u) if on(c, (p, u))
                    && (self.roof || with_wall || (stayed && i == k) || beside(c, (p, u), l)))
        };
        let (at, stood) = self.track(e, was.or(now).zip(now));
        let at = at.filter(|i| !taken.contains(i) && matches!(self.sk.curves.get(*i), Some(SketchCurve::Line { .. })));
        if e.state == LinkState::Linked && matches!(src, Src::Line(..)) {
            let found = Some(k).filter(|&i| fits(i)).or_else(|| (0..self.sk.curves.len()).find(|&i| fits(i)));
            return Ok(found.map_or((Event::MovedOff, at), |i| (Event::OnWall, Some(i))));
        }
        let event = match src {
            Src::Gone => Event::WallGone,
            _ if at.is_some_and(fits) => Event::OnWall,
            _ if at.is_none() || !stood => Event::MovedOff,
            Src::Bad => Event::NoLine,
            Src::Line(..) => Event::Refused,
        };
        Ok((event, at))
    }
}

fn same_link(a: &EdgeLink, b: &EdgeLink) -> bool {
    a.wall == b.wall && a.face == b.face && (a.offset - b.offset).abs() < TOL
}

/// Order in which links look for their edges: a released edge is nobody's any more, so no other
/// link may take it; then the edges that lie on their walls.
fn first_free(e: &LinkedEdge) -> u8 {
    match e.state {
        LinkState::Released => 0,
        LinkState::Linked => 1,
        _ => 2,
    }
}

/// Puts the links in the order in which they look for their edges: one that still has its own
/// edge, or went with its wall, comes before one that has to look for another edge.
fn in_turn(db: &Connection, look: &Look, links: &mut Vec<LinkedEdge>, walls: &HashMap<i64, (V2, V2)>) -> Result<(), Error> {
    let mut turn = vec![];
    for e in links.iter() {
        let was = walls.get(&e.link.wall).copied();
        let with_wall = was.zip(wall_ends(db, e.link.wall)?).is_some_and(|(w, n)| moved_whole(w, n));
        let own = look.seen(db, e, was, &BTreeSet::new())? == (Event::OnWall, Some(e.link.edge));
        let released = e.state == LinkState::Released;
        turn.push((!released && !own && !with_wall, first_free(e), *e));
    }
    turn.sort_by_key(|t| (t.1 != 0, t.0, t.1));
    *links = turn.into_iter().map(|t| t.2).collect();
    Ok(())
}

/// An outline was edited without its walls (a vertex dragged, added or removed, the host moved
/// alone): each linked edge is found again on its wall's line, or the link is released.
fn rematch(db: &Connection, edits: &Edits, mut inv: Inv, kind: &str, id: i64) -> Result<Inv, Error> {
    let links = load(db, kind, id)?;
    let outline = outline_sketch(db, kind, id)?;
    if links.is_empty() || outline.curves.is_empty() {
        return Ok(inv);
    }
    let mut sk = outline.clone();
    let mut numbered = true;
    if let Some(text) = stored_sketch(db, kind, id)? {
        let stored = parse_sketch(&text)?;
        let wrote = edits.wrote_sketch(db, kind, id)?;
        // a sketch with curves is tessellated in the host: only one that moved along can be read
        let curved = !stored.curves.iter().all(|c| matches!(c, SketchCurve::Line { .. }));
        if curved && !wrote {
            return Ok(inv);
        }
        let in_step = stored.curves.len() == outline.curves.len()
            && stored.curves.iter().all(|c| outline.curves.iter().any(|o| (o.start() - c.start()).len() < TOL));
        if in_step || curved {
            sk = stored;
        } else if wrote {
            return Ok(inv);
        } else {
            numbered = false;
            inv = inv.sql(
                "INSERT OR REPLACE INTO sketch(host_kind, host, data) VALUES (?1, ?2, ?3)",
                vec![kind.to_string().into(), id.into(), text.into()],
            );
            db.execute(
                "UPDATE sketch SET data=?3 WHERE host_kind=?1 AND host=?2",
                params![kind, id, sketch_text(&outline)],
            )?;
        }
    }
    let found = edits.before.outlines.iter().find(|o| o.0 == kind && o.1 == id).map(|o| &o.2);
    let look = Look { before: found.map(|f| (&f.sk, &f.links[..])), sk: &sk, numbered, roof: false };
    debug_assert!(!edits.before.skipped, "an operation of NO_OUTLINE wrote the outline of {kind} {id}");
    let mut taken = BTreeSet::new();
    let mut new = vec![];
    let mut order = links.clone();
    in_turn(db, &look, &mut order, &edits.before.walls)?;
    for mut e in order {
        let was = edits.before.walls.get(&e.link.wall).copied();
        let (event, at) = look.seen(db, &e, was, &taken)?;
        e.state = next(e.state, event);
        // an edge that is gone leaves its warning at its number, unless that edge is another link's
        e.link.edge = at.unwrap_or(e.link.edge);
        if e.link.edge < sk.curves.len() && taken.insert(e.link.edge) {
            new.push(e);
        }
    }
    let same = new.len() == links.len() && new.iter().all(|n| links.iter().any(|e| e.link.edge == n.link.edge && e.link.wall == n.link.wall && e.state == n.state));
    if !same {
        inv = snapshot(db, inv, kind, id)?;
        write_links(db, kind, id, &new)?;
    }
    Ok(inv)
}

/// A mirrored ring is written backwards: the links of a host without a sketch follow their edges.
pub(crate) fn reverse_edges(db: &Connection, mut inv: Inv, kind: &str, id: i64, rings: &[usize]) -> Result<Inv, Error> {
    ensure(db)?;
    let links = load(db, kind, id)?;
    if links.is_empty() || stored_sketch(db, kind, id)?.is_some() {
        return Ok(inv);
    }
    let new: Vec<LinkedEdge> = links
        .iter()
        .map(|e| {
            let mut first = 0;
            let mut e = *e;
            for &n in rings {
                if e.link.edge < first + n {
                    // edge k runs v[k] -> v[k+1]; backwards it starts at n-2-k
                    e.link.edge = first + (2 * n - 2 - (e.link.edge - first)) % n;
                    break;
                }
                first += n;
            }
            e
        })
        .collect();
    inv = snapshot(db, inv, kind, id)?;
    write_links(db, kind, id, &new)?;
    Ok(inv)
}

/// Pass of `Model::op`: walls (or their types) changed, or a host was deleted. Linked edges
/// follow their walls; links of deleted hosts go. Same transaction, so the same undo step.
pub(crate) fn after_op(db: &Connection, t: &Touch, edits: &Edits, inv: Inv) -> Result<Inv, Error> {
    let walls = t.touched(&["wall", "wall_type_layer"]);
    let edited = !edits.before.done && WATCH.iter().any(|t| edits.rows.contains_key(*t));
    if !walls && !edited && !t.deleted(&["slab", "roof", "ceiling", "shaft"]) {
        return Ok(inv);
    }
    let n: i64 = db.query_row("SELECT count(*) FROM boundary_link", [], |r| r.get(0))?;
    if n == 0 {
        return Ok(inv);
    }
    let mut mine = Inv::default();
    for &(kind, ..) in HOSTS {
        let gone: Vec<i64> = {
            let mut st = db.prepare(&format!(
                "SELECT DISTINCT host FROM boundary_link WHERE host_kind=?1 \
                 AND host NOT IN (SELECT id FROM {kind})"
            ))?;
            let v = st.query_map([kind], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        for h in gone {
            mine = snapshot(db, mine, kind, h)?;
            write_links(db, kind, h, &[])?;
        }
    }
    if edited {
        // also when walls were touched: a host moved with a wall it does not follow stays where it was put
        for (kind, h) in edits.hosts(db)? {
            mine = rematch(db, edits, mine, kind, h)?;
        }
    }
    if walls {
        let hosts: Vec<(String, i64)> = {
            let mut st = db.prepare("SELECT DISTINCT host_kind, host FROM boundary_link")?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            v
        };
        for (kind, h) in hosts {
            mine = refresh(db, mine, &kind, h)?;
        }
    }
    // the follow-up edits are newest: undo reverts them first
    Ok(mine.then(inv))
}

/// Part of «Done» in sketch mode: the host's links are re-matched to the new curves (an edge
/// moved off its wall, e.g. trimmed, is released), `given` links are added (replacing a link
/// on the same edge) and edges in `release` are unlinked. Returns the inverse and how many
/// links were released.
pub(crate) fn on_finish(
    db: &Connection,
    inv: Inv,
    (kind, id): (&str, i64),
    (before, sk): (&Sketch, &Sketch),
    given: &[EdgeLink],
    release: &[usize],
) -> Result<(Inv, usize), Error> {
    if host_of(kind).is_none() {
        return Ok((inv, 0));
    }
    let old = load(db, kind, id)?;
    if old.is_empty() && given.is_empty() {
        return Ok((inv, 0));
    }
    let inv = snapshot(db, inv, kind, id)?;
    let look = Look { before: Some((before, &old[..])), sk, numbered: true, roof: kind == "roof" };
    let mut cand: Vec<LinkedEdge> = given
        .iter()
        .map(|&link| LinkedEdge {
            link,
            state: LinkState::Linked,
        })
        .collect();
    let mut kept: Vec<LinkedEdge> =
        old.iter().filter(|o| !given.iter().any(|g| same_link(g, &o.link) || g.edge == o.link.edge)).copied().collect();
    in_turn(db, &look, &mut kept, &HashMap::new())?;
    cand.extend(kept);
    let mut taken = BTreeSet::new();
    let mut keep: Vec<LinkedEdge> = vec![];
    let mut released = 0;
    for mut e in cand {
        let free = e.state == LinkState::Released;
        let (event, at) = look.seen(db, &e, None, &taken)?;
        e.state = next(e.state, event);
        match at {
            // an edge moved off its wall here is an ordinary edge now
            Some(i) if !release.contains(&i) && (free || e.state != LinkState::Released) => {
                e.link.edge = i;
                taken.insert(i);
                keep.push(e);
            }
            _ if free && !at.is_some_and(|i| release.contains(&i)) => {}
            _ => released += 1,
        }
    }
    write_links(db, kind, id, &keep)?;
    Ok((inv, released))
}

/// A linked edge on a plan level that needs attention (plan warning colour).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoundaryWarning {
    pub host: SketchHost,
    pub edge: usize,
    pub a: V2,
    pub b: V2,
    pub state: LinkState,
}

fn host_enum(kind: &str, id: i64) -> Option<SketchHost> {
    Some(match kind {
        "slab" => SketchHost::Slab(id),
        "roof" => SketchHost::Roof(id),
        "ceiling" => SketchHost::Ceiling(id),
        "shaft" => SketchHost::Shaft(id),
        _ => return None,
    })
}

fn sketch_host(host: SketchHost) -> Result<(&'static str, i64), Error> {
    let (kind, id) = host.key();
    if host_of(kind).is_none() {
        return Err(Error::Invalid(format!("{kind} outlines cannot link to walls")));
    }
    Ok((kind, id))
}

impl Model {
    /// «Done» with edges picked from walls: one undo step. Returns how many links (given or
    /// existing) were released because no edge lies on their wall any more.
    pub fn finish_linked_sketch(
        &mut self,
        host: SketchHost,
        sk: &Sketch,
        links: &[EdgeLink],
    ) -> Result<usize, Error> {
        self.finish_sketch_links(host, sk, links, &[])
    }

    /// An outline drawn along walls follows them as one picked from them does: each straight edge
    /// lying on the axis or a face of a wall of the host's storey or the one below, and covered
    /// by it, is linked. A host with a sketch of its own is left as it is. Returns the links made.
    pub fn link_edges_on_walls(&mut self, host: SketchHost) -> Result<usize, Error> {
        let (kind, id) = sketch_host(host)?;
        ensure(&self.db)?;
        // floors and ceilings only: a roof's edges carry slopes a bound outline would not keep.
        // A sketch of its own is the person's
        if !matches!(kind, "slab" | "ceiling") || sketch_text_of(&self.db, kind, id)?.is_some() {
            return Ok(0);
        }
        let z: f64 = self.db.query_row(
            &format!("SELECT l.elevation FROM {kind} h JOIN level l ON l.id=h.level WHERE h.id=?1"),
            [id],
            |r| r.get(0),
        )?;
        let sk = outline_sketch(&self.db, kind, id)?;
        // walls standing on the host first for a floor, walls carrying it first for what is above
        let walls: Vec<i64> = {
            let below: Option<f64> =
                self.db.query_row("SELECT MAX(elevation) FROM level WHERE elevation<?1", [z - TOL], |r| r.get(0))?;
            let (first, then) = match kind {
                "slab" => (Some(z), below),
                _ => (below, Some(z)),
            };
            let mut st = self.db.prepare(
                "SELECT w.id FROM wall w JOIN level l ON l.id=w.level WHERE ABS(l.elevation-?1)<=1e-6 ORDER BY w.id",
            )?;
            let table = |t: &str| {
                self.db.query_row("SELECT count(*) FROM sqlite_master WHERE name=?1", [t], |r| r.get::<_, i64>(0)).map(|n| n > 0)
            };
            let (options, phases) = (table("option_member")?, table("elem_phase")?);
            let mut v = vec![];
            for e in [first, then].into_iter().flatten() {
                for w in st.query_map([e], |r| r.get(0))? {
                    let w: i64 = w?;
                    // a wall of another design option or a demolished one is not what the outline stands on
                    let option = |k: &str, r: i64| -> Result<Option<i64>, Error> {
                        if !options {
                            return Ok(None);
                        }
                        let sql = "SELECT option_id FROM option_member WHERE kind=?1 AND ref=?2";
                        Ok(self.db.query_row(sql, params![k, r], |x| x.get(0)).optional()?)
                    };
                    let gone = phases
                        && self.db.query_row(
                            "SELECT count(*) FROM elem_phase WHERE kind='wall' AND ref=?1 AND demolished IS NOT NULL",
                            [w],
                            |r| r.get::<_, i64>(0),
                        )? > 0;
                    if !gone && option("wall", w)? == option(kind, id)? {
                        v.push(w);
                    }
                }
            }
            v
        };
        let mut lines = vec![];
        for w in walls {
            let (a, b): (V2, V2) = self.db.query_row("SELECT ax, ay, bx, by FROM wall WHERE id=?1", [w], |r| {
                Ok((v2(r.get(0)?, r.get(1)?), v2(r.get(2)?, r.get(3)?)))
            })?;
            for face in [LinkFace::Axis, LinkFace::Left, LinkFace::Right] {
                if let Src::Line(p, u) = wall_line(&self.db, w, face, 0.0)? {
                    let (s, e) = ((a - p).dot(u), (b - p).dot(u));
                    lines.push((w, face, (p, u), s.min(e), s.max(e)));
                }
            }
        }
        let mut links = vec![];
        // the outer ring only: openings are not walls
        let outer: usize = self.db.query_row(
            &format!("SELECT count(*) FROM {kind}_vertex WHERE {kind}=?1 AND ring=(SELECT MIN(ring) FROM {kind}_vertex WHERE {kind}=?1)"),
            [id],
            |r| r.get(0),
        )?;
        for (edge, c) in sk.curves.iter().enumerate().take(outer) {
            let SketchCurve::Line { a, b } = *c else { continue };
            let found = lines.iter().find(|(_, _, line, s, e)| {
                if !(on_line(a, *line) && on_line(b, *line)) {
                    return false;
                }
                let (x, y) = ((a - line.0).dot(line.1), (b - line.0).dot(line.1));
                let covered = x.max(y).min(*e) - x.min(y).max(*s);
                // an edge to the outer face runs past the axis by the corner thickness
                covered > 0.8 * (x - y).abs()
            });
            if let Some(&(wall, face, ..)) = found {
                links.push(LinkedEdge { link: EdgeLink { edge, wall, face, offset: 0.0 }, state: LinkState::Linked });
            }
        }
        if links.is_empty() {
            return Ok(0);
        }
        let made = links.len();
        self.op("boundary_link", |db| {
            write_links(db, kind, id, &links)?;
            let by = vec![Value::from(kind.to_string()), Value::from(id)];
            let inv = Inv::default().sql("DELETE FROM boundary_link WHERE host_kind=?1 AND host=?2", by);
            Ok((made, id, inv))
        })
    }

    /// «Done» of sketch mode: new links added, edges in `release` unlinked («Unlink» while
    /// sketching), the rest re-matched. One undo step; returns released links.
    pub fn finish_sketch_links(
        &mut self,
        host: SketchHost,
        sk: &Sketch,
        links: &[EdgeLink],
        release: &[usize],
    ) -> Result<usize, Error> {
        if !(links.is_empty() && release.is_empty()) {
            sketch_host(host)?;
        }
        self.finish_sketch_with(host, sk, links, release)
    }

    /// Linked edges of the host with their state (empty — none).
    pub fn boundary_links(&self, host: SketchHost) -> Result<Vec<LinkedEdge>, Error> {
        let (kind, id) = host.key();
        if host_of(kind).is_none() {
            return Ok(vec![]);
        }
        load(&self.db, kind, id)
    }

    /// Edges on `level` whose source wall was deleted or which cannot follow; one query when
    /// there are none (drawn every frame).
    pub fn boundary_warnings(&self, level: i64) -> Result<Vec<BoundaryWarning>, Error> {
        let rows: Vec<(String, i64, i64, i64)> = {
            let mut st = self.db.prepare_cached(
                "SELECT host_kind, host, edge, state FROM boundary_link WHERE state<>0 \
                 ORDER BY host_kind, host, edge",
            )?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<_, _>>()?;
            v
        };
        let mut out = vec![];
        for (kind, id, edge, state) in rows {
            let (Some(host), Some(_)) = (host_enum(&kind, id), host_of(&kind)) else {
                continue;
            };
            let lv: Option<i64> = self
                .db
                .query_row(&format!("SELECT level FROM {kind} WHERE id=?1"), [id], |r| {
                    r.get(0)
                })
                .optional()?;
            if lv != Some(level) {
                continue;
            }
            let Some(text) = sketch_text_of(&self.db, &kind, id)? else {
                continue;
            };
            let sk = parse_sketch(&text)?;
            if let Some(&SketchCurve::Line { a, b }) = sk.curves.get(edge.max(0) as usize) {
                out.push(BoundaryWarning {
                    host,
                    edge: edge.max(0) as usize,
                    a,
                    b,
                    state: LinkState::from_code(state),
                });
            }
        }
        Ok(out)
    }

    /// «Unlink»: the edges stay where they are and stop following (`edges` empty — all).
    /// Nothing linked is an error, so no empty undo step is recorded.
    pub fn unlink_boundary_edges(
        &mut self,
        host: SketchHost,
        edges: &[usize],
    ) -> Result<usize, Error> {
        let (kind, id) = sketch_host(host)?;
        self.drop_links(kind, id, "boundary_unlink", |e| {
            edges.is_empty() || edges.contains(&e.link.edge)
        })
    }

    /// Accepts edges whose source wall was deleted: they become ordinary free edges.
    pub fn accept_lost_edges(&mut self, host: SketchHost) -> Result<usize, Error> {
        let (kind, id) = sketch_host(host)?;
        self.drop_links(kind, id, "boundary_accept", |e| {
            e.state == LinkState::SourceLost
        })
    }

    fn drop_links(
        &mut self,
        kind: &'static str,
        id: i64,
        op: &str,
        pick: impl Fn(&LinkedEdge) -> bool,
    ) -> Result<usize, Error> {
        self.op(op, |db| {
            let all = load(db, kind, id)?;
            let rest: Vec<LinkedEdge> = all.iter().filter(|e| !pick(*e)).copied().collect();
            let n = all.len() - rest.len();
            if n == 0 {
                return Err(Error::Invalid("no linked edge to release".into()));
            }
            let inv = snapshot(db, Inv::default(), kind, id)?;
            write_links(db, kind, id, &rest)?;
            Ok((n, id, inv))
        })
    }

    /// «Re-pick»: edge `edge` follows `face` of `wall` from now on and moves onto it in the
    /// same step. Fails (nothing changes) if the outline cannot follow the new wall.
    pub fn relink_boundary_edge(
        &mut self,
        host: SketchHost,
        link: EdgeLink,
    ) -> Result<(), Error> {
        let (kind, id) = sketch_host(host)?;
        self.op(&format!("{kind}_sketch"), |db| {
            let text = sketch_text_of(db, kind, id)?
                .ok_or_else(|| Error::Invalid(format!("{kind} {id} has no sketch")))?;
            let sk = parse_sketch(&text)?;
            if !matches!(sk.curves.get(link.edge), Some(SketchCurve::Line { .. })) {
                return Err(Error::Invalid("only a straight edge can link to a wall".into()));
            }
            let mut es = load(db, kind, id)?;
            es.retain(|e| e.link.edge != link.edge);
            es.push(LinkedEdge {
                link,
                state: LinkState::Linked,
            });
            let inv = snapshot(db, Inv::default(), kind, id)?;
            write_links(db, kind, id, &es)?;
            let inv = refresh(db, inv, kind, id)?;
            let now = load(db, kind, id)?;
            if !now
                .iter()
                .any(|e| e.link.edge == link.edge && e.state == LinkState::Linked)
            {
                return Err(Error::Invalid("the outline cannot follow this wall".into()));
            }
            Ok(((), id, inv))
        })
    }

    /// Trim/extend: end `end` (0 start, 1 end) of edge `edge` moves to `to` together with the
    /// neighbour corner. Only this edge is released; other linked edges keep following.
    pub fn trim_boundary_edge(
        &mut self,
        host: SketchHost,
        edge: usize,
        end: usize,
        to: (f64, f64),
    ) -> Result<(), Error> {
        let (kind, id) = sketch_host(host)?;
        let to = v2(to.0, to.1);
        if !(to.x.is_finite() && to.y.is_finite()) || end > 1 {
            return Err(Error::Invalid("bad trim point".into()));
        }
        self.op(&format!("{kind}_sketch"), |db| {
            let text = sketch_text_of(db, kind, id)?
                .ok_or_else(|| Error::Invalid(format!("{kind} {id} has no sketch")))?;
            let old = parse_sketch(&text)?;
            let Some(&SketchCurve::Line { a, b }) = old.curves.get(edge) else {
                return Err(Error::Invalid("only a straight edge can be trimmed".into()));
            };
            let p = if end == 0 { a } else { b };
            let mut new = old.clone();
            for c in &mut new.curves {
                if let SketchCurve::Line { a, b } = c {
                    for q in [a, b] {
                        if (*q - p).len() < TOL {
                            *q = to;
                        }
                    }
                } else if (c.start() - p).len() < TOL || (c.end() - p).len() < TOL {
                    return Err(Error::Invalid("the corner meets a curve".into()));
                }
            }
            let mut es = load(db, kind, id)?;
            let mut inv = snapshot(db, Inv::default(), kind, id)?;
            es.retain(|e| e.link.edge != edge);
            write_links(db, kind, id, &es)?;
            if !write_outline(db, &mut inv, kind, id, &old, &new)? {
                return Err(Error::Invalid("the trimmed outline is not valid".into()));
            }
            let inv = refresh(db, inv, kind, id)?;
            Ok(((), id, inv))
        })
    }
}

#[cfg(test)]
#[path = "boundary_link_tests.rs"]
mod tests;
