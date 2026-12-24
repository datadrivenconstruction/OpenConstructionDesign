// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Element modification: move, copy, rotate, mirror, arrays, offset, trim/extend, split, align.
//! Each call is one transaction and one undo step; on error the state is unchanged. Openings and
//! panels follow their host via `along`/indices, dimensions that reference elements stay
//! associative, and joints and rooms are recomputed by `regenerate`.

use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol};
use rusqlite::{params, types::Value, Connection, OptionalExtension};
use std::collections::HashMap;

use crate::annot::{parse_ref, refs_text};
use crate::ops::{Inv, Snapshots};
use crate::wall_near::{Around, Axis};
use crate::walls::{parse_top_profile, split_in, top_profile_text};
use crate::{DimRef, Error, Model};

type P = (f64, f64);
const EPS: f64 = 1e-9;

/// An element that can be modified.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Wall(i64),
    /// Door/window/opening: on its own it can only be moved and copied along its host.
    Opening(i64),
    Curtain(i64),
    Slab(i64),
    Room(i64),
    RoomSep(i64),
    /// Section or elevation (`view_def`).
    View(i64),
    Dim(i64),
    /// Component: with a wall host it moves along and across the wall; without a host any
    /// transform applies (a mirror toggles `mirror`).
    Component(i64),
    /// Utility run: axis points in plan, elevations are kept.
    MepRun(i64),
    /// Typed solid: any transform changes the work plane.
    Solid(i64),
    /// Imported solid without a parametric model (`mesh`): move, rotate, mirror,
    /// and copy together with its properties.
    Mesh(i64),
    /// Column, beam, utility run, ceiling: any transform in plan.
    Column(i64),
    Beam(i64),
    Ceiling(i64),
    /// Ramp: axis in plan; point order (bottom to top) is kept, also under a mirror.
    Ramp(i64),
    /// Roof: outline, slope arrow or axis in plan; elevations are kept.
    Roof(i64),
    /// Shaft: outline in plan; levels and offsets are kept, and the outline stays counter-clockwise,
    /// also under a mirror.
    Shaft(i64),
    /// Grid line: the whole axis moves, rotates, mirrors and copies (a copy gets the next name).
    Grid(i64),
    /// Reference plane: the line moves, rotates, mirrors and copies.
    RefPlane(i64),
    /// Footing, strip footing, raft, brace, truss, beam system: plan placement; elements that
    /// follow a host refuse to move alone.
    Footing(i64),
    StripFooting(i64),
    Raft(i64),
    Brace(i64),
    Truss(i64),
    BeamSystem(i64),
    /// Conceptual form: moved and copied (hosted walls and floors follow); a turn or mirror is
    /// refused, because the form history has no rotated step.
    Mass(i64),
    /// Terrain: every plan coordinate of its points, lines, boundary, regions and pads; the
    /// elevations stay.
    Topo(i64),
    /// Zone: a group of rooms, it moves, turns and copies through its rooms.
    Zone(i64),
    /// Stair, railing: plan placement. A railing on a stair rides along with it.
    Stair(i64),
    Railing(i64),
    /// Annotation (`anno`): its points in view coordinates move, turn, mirror and copy; text
    /// stays readable after a mirror.
    Anno(i64),
}

/// Spacing of a linear array.
#[derive(Clone, Copy, Debug)]
pub enum Spacing {
    /// Vector between adjacent instances.
    Step(P),
    /// Vector from the first to the last instance.
    Fit(P),
}

/// Boundary for trim/extend.
#[derive(Clone, Copy, Debug)]
pub enum Reference {
    /// Axis of a straight wall.
    Wall(i64),
    Line(P, P),
}

/// What is aligned to the reference line; the whole owning element moves.
#[derive(Clone, Copy, Debug)]
pub enum AlignEdge {
    WallAxis(i64),
    /// `face` 0 is the `offset0` face (left of the axis), 1 is the opposite one.
    WallFace {
        wall: i64,
        face: u8,
    },
    /// Edge of a slab's outer outline from vertex `idx` to the next.
    SlabEdge {
        slab: i64,
        idx: usize,
    },
    /// Axis of a line element that is not a wall; the point picks the piece of a polyline.
    LineAxis(Target, P),
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ModifyError {
    #[error("nothing selected")]
    Empty,
    #[error("{0:?} not found")]
    NotFound(Target),
    #[error("{0} is not supported for {1:?}")]
    Unsupported(&'static str, Target),
    #[error("lines are parallel")]
    Parallel,
    #[error("edge is not parallel to the reference")]
    NotParallel,
    #[error("count must be at least 2")]
    BadCount,
    #[error("more than {0} copies")]
    TooMany(usize),
    #[error("degenerate result for {0:?}")]
    Degenerate(Target),
    #[error("opening {0} would fall outside its wall")]
    OpeningOutside(i64),
    #[error("component {0} would fall outside its wall")]
    ComponentOutside(i64),
    #[error("point is not on wall {0}")]
    OffWall(i64),
    #[error("the picked point lies on the boundary")]
    OnBoundary,
    /// A line element that cannot be cut or moved this way: reason key and what it names.
    #[error("{}", line_ops::why_text(.0, .1))]
    Line(&'static str, String),
}

fn me<T>(e: ModifyError) -> Result<T, Error> {
    Err(Error::Modify(e))
}

/// Orthogonal plane transform: p' = m·p + t (det −1 is a mirror).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Xf {
    pub(crate) m: [[f64; 2]; 2],
    pub(crate) t: P,
    /// Uniform scale factor of `m` (1 for a rigid motion); directions divide it out.
    k: f64,
}

impl Xf {
    fn translate(v: P) -> Self {
        Xf {
            m: [[1.0, 0.0], [0.0, 1.0]],
            t: v,
            k: 1.0,
        }
    }
    /// Frame of a turned group instance: flip across the vertical axis through `c` when
    /// `mirror`, then rotate by `ang` about `c`.
    pub(crate) fn about(c: P, ang: f64, mirror: bool) -> Self {
        let (s, co) = ang.sin_cos();
        let f = if mirror { -1.0 } else { 1.0 };
        let m = [[co * f, -s], [s * f, co]];
        let r = mul(m, c);
        Xf {
            m,
            t: (c.0 - r.0, c.1 - r.1),
            k: 1.0,
        }
    }
    /// Inverse of a rigid motion or mirror.
    pub(crate) fn inv(&self) -> Self {
        let m = [[self.m[0][0], self.m[1][0]], [self.m[0][1], self.m[1][1]]];
        let r = mul(m, self.t);
        Xf {
            m,
            t: (-r.0, -r.1),
            k: 1.0,
        }
    }
    fn rotate(c: P, ang: f64) -> Self {
        let (s, co) = ang.sin_cos();
        let m = [[co, -s], [s, co]];
        let r = mul(m, c);
        Xf {
            m,
            t: (c.0 - r.0, c.1 - r.1),
            k: 1.0,
        }
    }
    /// Uniform scale by `k > 0` about `c`.
    fn scale(c: P, k: f64) -> Self {
        Xf {
            m: [[k, 0.0], [0.0, k]],
            t: (c.0 - k * c.0, c.1 - k * c.1),
            k,
        }
    }
    fn mirror(a: P, b: P) -> Option<Self> {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.hypot(dy);
        if l < EPS {
            return None;
        }
        let (ux, uy) = (dx / l, dy / l);
        let m = [
            [2.0 * ux * ux - 1.0, 2.0 * ux * uy],
            [2.0 * ux * uy, 2.0 * uy * uy - 1.0],
        ];
        let r = mul(m, a);
        Some(Xf {
            m,
            t: (a.0 - r.0, a.1 - r.1),
            k: 1.0,
        })
    }
    fn curve(&self, c: &mut ddc_geom::sketch::SketchCurve) {
        use ddc_geom::sketch::SketchCurve as C;
        let at = |p: &mut ddc_geom::math::V2| {
            let q = self.p((p.x, p.y));
            (p.x, p.y) = q;
        };
        let turn = |a: f64| {
            let d = self.v((a.cos(), a.sin()));
            d.1.atan2(d.0)
        };
        let flip = if self.mirrored() { -1.0 } else { 1.0 };
        match c {
            C::Line { a, b } => {
                at(a);
                at(b);
            }
            C::Arc { c, r, a0, sweep } => {
                at(c);
                *r *= self.k;
                *a0 = turn(*a0);
                *sweep *= flip;
            }
            C::Ellipse { c, rx, ry, rot, t0, sweep } => {
                at(c);
                *rx *= self.k;
                *ry *= self.k;
                *rot = turn(*rot);
                *t0 *= flip;
                *sweep *= flip;
            }
            C::Spline { ctrl } => ctrl.iter_mut().for_each(at),
        }
    }
    pub(crate) fn mirrored(&self) -> bool {
        self.m[0][0] * self.m[1][1] - self.m[0][1] * self.m[1][0] < 0.0
    }
    pub(crate) fn p(&self, p: P) -> P {
        let r = mul(self.m, p);
        (r.0 + self.t.0, r.1 + self.t.1)
    }
    fn v(&self, v: P) -> P {
        mul(self.m, v)
    }
    /// Image of a direction with its length kept (a scale only moves points).
    fn dir(&self, v: P) -> P {
        let r = mul(self.m, v);
        if self.k == 1.0 {
            r
        } else {
            (r.0 / self.k, r.1 / self.k)
        }
    }
    fn scales(&self) -> bool {
        self.k != 1.0
    }
}

fn mul(m: [[f64; 2]; 2], p: P) -> P {
    (m[0][0] * p.0 + m[0][1] * p.1, m[1][0] * p.0 + m[1][1] * p.1)
}

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}
fn scale(a: P, k: f64) -> P {
    (a.0 * k, a.1 * k)
}
fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn len(a: P) -> f64 {
    a.0.hypot(a.1)
}
fn unit(a: P) -> P {
    scale(a, 1.0 / len(a))
}
/// Left normal.
fn left(u: P) -> P {
    (-u.1, u.0)
}

/// Intersection of lines p+s·u and q+t·w.
fn intersect(p: P, u: P, q: P, w: P) -> Option<P> {
    let d = cross(u, w);
    if d.abs() < 1e-12 * len(u) * len(w) {
        return None;
    }
    let s = cross(sub(q, p), w) / d;
    Some(add(p, scale(u, s)))
}

/// All tables that may change; new rows are undone via the rowid watermark.
const TABLES: [&str; 46] = [
    "wall",
    "opening",
    "curtain_wall",
    "curtain_panel",
    "slab",
    "slab_vertex",
    "room",
    "room_sep",
    "view_def",
    "dim",
    "prop",
    "mep_run",
    "solid",
    "solid_host",
    "mesh",
    "comp",
    "col",
    "beam",
    "ceiling",
    "ceiling_vertex",
    "ramp",
    "roof",
    "roof_vertex",
    "skylight",
    "shaft",
    "shaft_vertex",
    "grid",
    "ref_plane",
    "iso_footing",
    "strip_footing",
    "raft",
    "raft_vertex",
    "brace",
    "truss",
    "beam_system",
    "beam_system_vertex",
    "mass",
    "mass_paint",
    "mass_host",
    "toposolid",
    "topo_point",
    "topo_region",
    "topo_pad",
    "zone",
    "zone_room",
    "anno",
];

#[derive(Clone, Copy)]
struct WallRow {
    a: P,
    b: P,
    bulge: f64,
}

fn wall_row(db: &Connection, id: i64) -> Result<WallRow, Error> {
    db.query_row(
        "SELECT ax,ay,bx,by,bulge FROM wall WHERE id=?1",
        [id],
        |r| {
            Ok(WallRow {
                a: (r.get(0)?, r.get(1)?),
                b: (r.get(2)?, r.get(3)?),
                bulge: r.get(4)?,
            })
        },
    )
    .or_else(|_| me(ModifyError::NotFound(Target::Wall(id))))
}

fn arc_of(w: &WallRow, t: Target) -> Result<ArcAxis, Error> {
    ArcAxis::new(v2(w.a.0, w.a.1), v2(w.b.0, w.b.1), w.bulge, Tol::default())
        .or_else(|_| me(ModifyError::Degenerate(t)))
}

fn axis_len(w: &WallRow, t: Target) -> Result<f64, Error> {
    if w.bulge == 0.0 {
        Ok(len(sub(w.b, w.a)))
    } else {
        Ok(arc_of(w, t)?.length())
    }
}

fn exists(db: &Connection, table: &str, id: i64) -> Result<bool, Error> {
    Ok(db.query_row(
        &format!("SELECT count(*) FROM {table} WHERE id=?1"),
        [id],
        |r| r.get::<_, i64>(0),
    )? > 0)
}

pub(crate) fn table_of(t: Target) -> (&'static str, i64) {
    match t {
        Target::Wall(i) => ("wall", i),
        Target::Opening(i) => ("opening", i),
        Target::Curtain(i) => ("curtain_wall", i),
        Target::Slab(i) => ("slab", i),
        Target::Room(i) => ("room", i),
        Target::RoomSep(i) => ("room_sep", i),
        Target::View(i) => ("view_def", i),
        Target::Dim(i) => ("dim", i),
        Target::Component(i) => ("comp", i),
        Target::MepRun(i) => ("mep_run", i),
        Target::Solid(i) => ("solid", i),
        Target::Mesh(i) => ("mesh", i),
        Target::Column(i) => ("col", i),
        Target::Beam(i) => ("beam", i),
        Target::Ceiling(i) => ("ceiling", i),
        Target::Ramp(i) => ("ramp", i),
        Target::Roof(i) => ("roof", i),
        Target::Shaft(i) => ("shaft", i),
        Target::Grid(i) => ("grid", i),
        Target::RefPlane(i) => ("ref_plane", i),
        Target::Footing(i) => ("iso_footing", i),
        Target::StripFooting(i) => ("strip_footing", i),
        Target::Raft(i) => ("raft", i),
        Target::Brace(i) => ("brace", i),
        Target::Truss(i) => ("truss", i),
        Target::BeamSystem(i) => ("beam_system", i),
        Target::Mass(i) => ("mass", i),
        Target::Topo(i) => ("toposolid", i),
        Target::Zone(i) => ("zone", i),
        Target::Stair(i) => ("stair", i),
        Target::Railing(i) => ("railing", i),
        Target::Anno(i) => ("anno", i),
    }
}

/// The modifiable target of a table row, if the table is one.
pub(crate) fn target_in(table: &str, id: i64) -> Option<Target> {
    Some(match table {
        "wall" => Target::Wall(id),
        "opening" => Target::Opening(id),
        "curtain_wall" => Target::Curtain(id),
        "slab" => Target::Slab(id),
        "room" => Target::Room(id),
        "room_sep" => Target::RoomSep(id),
        "comp" => Target::Component(id),
        "mep_run" => Target::MepRun(id),
        "solid" => Target::Solid(id),
        "mesh" => Target::Mesh(id),
        "col" => Target::Column(id),
        "beam" => Target::Beam(id),
        "ceiling" => Target::Ceiling(id),
        "ramp" => Target::Ramp(id),
        "roof" => Target::Roof(id),
        "shaft" => Target::Shaft(id),
        "grid" => Target::Grid(id),
        "ref_plane" => Target::RefPlane(id),
        "iso_footing" => Target::Footing(id),
        "strip_footing" => Target::StripFooting(id),
        "raft" => Target::Raft(id),
        "brace" => Target::Brace(id),
        "truss" => Target::Truss(id),
        "beam_system" => Target::BeamSystem(id),
        "mass" => Target::Mass(id),
        "toposolid" => Target::Topo(id),
        "zone" => Target::Zone(id),
        "stair" => Target::Stair(id),
        "railing" => Target::Railing(id),
        _ => return None,
    })
}

/// Turns group members (a whole instance) by `xf`; members of a kind that cannot be turned refuse.
pub(crate) fn turn_members(
    db: &Connection,
    s: &mut Snapshots,
    ms: &[(String, i64)],
    xf: &Xf,
) -> Result<(), Error> {
    let mut ts = vec![];
    for (k, id) in ms {
        match target_in(k, *id) {
            Some(t) => ts.push(t),
            None => {
                return Err(Error::Invalid(format!(
                    "group: {k} members cannot be rotated or mirrored"
                )))
            }
        }
    }
    if ts.is_empty() {
        return Ok(());
    }
    validate(db, &ts)?;
    apply(db, s, &ts, *xf, false)?;
    Ok(())
}

/// Copies rows `table WHERE col=val`, overriding columns `set`; returns (old rowid, new rowid) pairs.
fn dup_rows(
    db: &Connection,
    table: &str,
    col: &str,
    val: i64,
    set: &[(&str, i64)],
) -> Result<Vec<(i64, i64)>, Error> {
    let cols: Vec<String> = {
        let mut st = db.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?;
        let v = st
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        v.into_iter().filter(|c| c != "id").collect()
    };
    let exprs: Vec<String> = cols
        .iter()
        .map(|c| match set.iter().position(|s| s.0 == c) {
            Some(k) => format!("?{}", k + 2),
            None => c.clone(),
        })
        .collect();
    let sql = format!(
        "INSERT INTO {table}({}) SELECT {} FROM {table} WHERE rowid=?1",
        cols.join(","),
        exprs.join(",")
    );
    let rows: Vec<i64> = {
        let mut st = db.prepare(&format!(
            "SELECT rowid FROM {table} WHERE {col}=?1 ORDER BY rowid"
        ))?;
        let v = st
            .query_map([val], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        v
    };
    let mut out = vec![];
    for r in rows {
        let mut args = vec![Value::Integer(r)];
        args.extend(set.iter().map(|s| Value::Integer(s.1)));
        db.execute(&sql, rusqlite::params_from_iter(args.iter()))?;
        out.push((r, db.last_insert_rowid()));
    }
    Ok(out)
}

/// Component that fills the opening.
fn fill_of(db: &Connection, opening: i64) -> Result<Option<i64>, Error> {
    let sql = "SELECT l.comp FROM opening_comp l JOIN comp c ON c.id=l.comp WHERE l.opening=?1";
    Ok(db.query_row(sql, [opening], |r| r.get(0)).optional()?)
}

/// Snapshots all rows of an element and its children before the change.
fn save(db: &Connection, s: &mut Snapshots, t: Target) -> Result<(), Error> {
    let (table, id) = table_of(t);
    s.save(db, table, "id", id)?;
    match t {
        Target::Wall(i) => {
            s.save(db, "opening", "wall", i)?;
            s.save(db, "comp", "host_wall", i)?;
            s.save(db, "wall_profile", "wall", i)?;
        }
        Target::Opening(i) => {
            if let Some(c) = fill_of(db, i)? {
                s.save(db, "comp", "id", c)?;
            }
        }
        Target::Curtain(i) => s.save(db, "curtain_panel", "cw", i)?,
        Target::Slab(i) => s.save(db, "slab_vertex", "slab", i)?,
        Target::Solid(i) => s.save(db, "solid_host", "solid", i)?,
        Target::Ceiling(i) => s.save(db, "ceiling_vertex", "ceiling", i)?,
        Target::Raft(i) => s.save(db, "raft_vertex", "raft", i)?,
        Target::BeamSystem(i) => s.save(db, "beam_system_vertex", "sys", i)?,
        Target::Railing(i) => s.save(db, "railing_vertex", "railing", i)?,
        Target::Roof(i) => {
            s.save(db, "roof_vertex", "roof", i)?;
            s.save(db, "skylight", "roof", i)?;
            s.save(db, "wall", "top_roof", i)?;
        }
        Target::Shaft(i) => s.save(db, "shaft_vertex", "shaft", i)?,
        Target::Mass(i) => {
            s.save(db, "mass_paint", "mass", i)?;
            s.save(db, "mass_host", "mass", i)?;
        }
        Target::Topo(i) => {
            s.save(db, "topo_point", "topo", i)?;
            s.save(db, "topo_region", "topo", i)?;
            s.save(db, "topo_pad", "topo", i)?;
        }
        Target::Zone(i) => {
            s.save(db, "zone_room", "zone", i)?;
            for r in crate::zones::rooms_of(db, i)? {
                s.save(db, "room", "id", r)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Mapping of old ids to new ones when copying (to rebind dimensions).
#[derive(Default)]
struct Remap {
    walls: HashMap<i64, i64>,
    openings: HashMap<i64, i64>,
    cols: HashMap<i64, i64>,
    beams: HashMap<i64, i64>,
    /// Copied opening -> copy of the component that fills it.
    fills: HashMap<i64, i64>,
    /// Elements whose edges carry railings: (table, id).
    hosts: HashMap<(&'static str, i64), i64>,
}

fn validate(db: &Connection, ts: &[Target]) -> Result<(), Error> {
    if ts.is_empty() {
        return me(ModifyError::Empty);
    }
    for &t in ts {
        let (table, id) = table_of(t);
        if !exists(db, table, id)? {
            return me(ModifyError::NotFound(t));
        }
    }
    Ok(())
}

/// A group instance is held by its definition: scaling one member would break the definition.
fn reject_group_scale(db: &Connection, ts: &[Target], copy: bool) -> Result<(), Error> {
    if copy {
        return Ok(());
    }
    let mut st = db.prepare_cached("SELECT count(*) FROM group_member WHERE kind=?1 AND ref=?2")?;
    for t in ts {
        let (k, id) = table_of(*t);
        let n: i64 = st.query_row(params![k, id], |r| r.get(0))?;
        if n > 0 {
            return Err(Error::Invalid("group members cannot be scaled: ungroup first".into()));
        }
    }
    Ok(())
}

/// Kinds with a plan scale; hosted ones only together with their host.
fn scalable(db: &Connection, t: Target, ts: &[Target]) -> Result<(), Error> {
    let no = |what| me(ModifyError::Unsupported(what, t));
    match t {
        Target::Wall(_)
        | Target::Curtain(_)
        | Target::Slab(_)
        | Target::Room(_)
        | Target::RoomSep(_)
        | Target::View(_)
        | Target::Dim(_)
        | Target::MepRun(_)
        | Target::Column(_)
        | Target::Beam(_)
        | Target::Ceiling(_)
        | Target::Roof(_)
        | Target::Shaft(_)
        | Target::Grid(_)
        | Target::RefPlane(_)
        | Target::Zone(_) => Ok(()),
        Target::Opening(o) => {
            if ts.contains(&Target::Wall(host_of(db, o)?)) {
                Ok(())
            } else {
                no("scale of an opening without its wall")
            }
        }
        Target::Component(c) => {
            let h: Option<i64> =
                db.query_row("SELECT host_wall FROM comp WHERE id=?1", [c], |r| r.get(0))?;
            match h {
                Some(w) if !ts.contains(&Target::Wall(w)) => {
                    no("scale of a wall-hosted component without its wall")
                }
                _ => Ok(()),
            }
        }
        Target::Mesh(_) | Target::Solid(_) => no("scale of a body"),
        Target::Mass(_) => no("scale of a mass"),
        Target::Topo(_) => no("scale of a terrain"),
        Target::Ramp(_) => no("scale of a ramp"),
        Target::Footing(_)
        | Target::StripFooting(_)
        | Target::Raft(_)
        | Target::Brace(_)
        | Target::Truss(_)
        | Target::BeamSystem(_) => no("scale of a structural element"),
        // stairs and railings keep riser and post sizes; newer kinds are refused until handled
        _ => no("scale of this kind"),
    }
}

fn host_of(db: &Connection, opening: i64) -> Result<i64, Error> {
    Ok(
        db.query_row("SELECT wall FROM opening WHERE id=?1", [opening], |r| {
            r.get(0)
        })?,
    )
}

/// Processing order: hosts before dimensions, so dimensions see the new ids.
fn ordered(ts: &[Target]) -> Vec<Target> {
    let rank = |t: &Target| match t {
        Target::Dim(_) => 3,
        // solids after walls: a copy of a void refers to the copy of its base wall
        Target::Opening(_) | Target::Component(_) | Target::Solid(_) => 1,
        // after their hosts (column, wall, beam) so a copy can be re-hosted
        Target::Footing(_) | Target::StripFooting(_) | Target::Brace(_) => 1,
        // a railing on an edge after its host
        Target::Railing(_) => 1,
        // walls attached to the roof are placed first: their top profile follows the final roof
        Target::Roof(_) => 2,
        // hosted walls and floors are placed first; the form then puts them on its faces
        Target::Mass(_) => 2,
        _ => 0,
    };
    let mut v: Vec<Target> = vec![];
    for t in ts {
        if !v.contains(t) {
            v.push(*t);
        }
    }
    v.sort_by_key(rank);
    v
}

/// Applies `xf` to the elements (or to their copies when `copy`); new elements follow the order of `ts`.
pub(crate) fn apply(
    db: &Connection,
    s: &mut Snapshots,
    ts: &[Target],
    xf: Xf,
    copy: bool,
) -> Result<Vec<Target>, Error> {
    let ts = ordered(ts);
    let mut shifted: Vec<i64> = vec![];
    let walls: Vec<i64> = ts
        .iter()
        .filter_map(|t| match t {
            Target::Wall(i) => Some(*i),
            _ => None,
        })
        .collect();
    let splines = crate::wall_spline::whole_groups(db, &walls)?;
    if copy && !splines.is_empty() {
        crate::wall_edit::ensure(db)?;
        for t in ["wall_spline", "wall_spline_piece", "wall_join"] {
            s.watermark(db, t)?;
        }
    }
    // a room of a selected zone moves with the zone, once
    let mut zoned: Vec<i64> = vec![];
    for t in &ts {
        if let Target::Zone(z) = t {
            zoned.extend(crate::zones::rooms_of(db, *z)?);
        }
    }
    let mut map = Remap::default();
    let mut out = vec![];
    let mut loaded = vec![];
    if copy {
        crate::datum_xf::watermarks(db, s, &ts)?;
    }
    let fol = if copy {
        vec![]
    } else {
        crate::datum_xf::followers(db, &ts)?
    };
    for &t in &ts {
        let (table, id0) = table_of(t);
        if matches!(t, Target::Room(r) if zoned.contains(&r)) {
            continue;
        }
        if let Target::Opening(o) = t {
            if walls.contains(&host_of(db, o)?) {
                continue; // goes along with its host
            }
        }
        if let Target::Component(c) = t {
            let h: Option<i64> =
                db.query_row("SELECT host_wall FROM comp WHERE id=?1", [c], |r| r.get(0))?;
            if h.is_some_and(|h| walls.contains(&h)) {
                continue;
            }
            // the fill of a selected opening moves with it, once
            let sql = "SELECT opening FROM opening_comp WHERE comp=?1";
            let o: Option<i64> = db.query_row(sql, [c], |r| r.get(0)).optional()?;
            if o.is_some_and(|o| ts.contains(&Target::Opening(o))) {
                continue;
            }
        }
        let hosted =
            crate::struct_xf::rides_along(db, t, &ts)? || crate::datum_xf::rides_along(db, t, &ts)?;
        if hosted && !copy {
            continue; // follows its host, which moves in the same gesture
        }
        let id = if copy {
            let n = match t {
                // the name is unique: the copy takes the next free one
                Target::Grid(_) => crate::datum::copy_grid_row(db, id0)?,
                _ => dup_rows(db, table, "id", id0, &[])?[0].1,
            };
            if crate::edge_host::host_kind(table).is_some() {
                map.hosts.insert((table, id0), n);
            }
            match t {
                Target::Railing(_) => {
                    dup_rows(db, "railing_vertex", "railing", id0, &[("railing", n)])?;
                }
                Target::Wall(_) => {
                    map.walls.insert(id0, n);
                    for (o, no) in dup_rows(db, "opening", "wall", id0, &[("wall", n)])? {
                        map.openings.insert(o, no);
                    }
                    dup_rows(db, "comp", "host_wall", id0, &[("host_wall", n)])?;
                    dup_rows(db, "wall_profile", "wall", id0, &[("wall", n)])?;
                }
                Target::Opening(_) => {
                    map.openings.insert(id0, n);
                    // linked to the new opening by place when the operation ends
                    if let Some(c) = fill_of(db, id0)? {
                        let nc = dup_rows(db, "comp", "id", c, &[])?[0].1;
                        db.execute(
                            "INSERT INTO prop(kind,ref,key,value,unit) \
                             SELECT kind,?2,key,value,unit FROM prop WHERE kind='comp' AND ref=?1",
                            params![c, nc],
                        )?;
                        map.fills.insert(n, nc);
                    }
                }
                Target::Column(_) => {
                    map.cols.insert(id0, n);
                }
                Target::Beam(_) => {
                    map.beams.insert(id0, n);
                }
                Target::Curtain(_) => {
                    dup_rows(db, "curtain_panel", "cw", id0, &[("cw", n)])?;
                }
                Target::Slab(_) => {
                    dup_rows(db, "slab_vertex", "slab", id0, &[("slab", n)])?;
                }
                Target::Solid(_) => {
                    dup_rows(db, "solid_host", "solid", id0, &[("solid", n)])?;
                    for (w, nw) in &map.walls {
                        db.execute(
                            "UPDATE solid_host SET ref=?3 WHERE solid=?1 AND kind='wall' AND ref=?2",
                            params![n, w, nw],
                        )?;
                    }
                }
                Target::Ceiling(_) => {
                    dup_rows(db, "ceiling_vertex", "ceiling", id0, &[("ceiling", n)])?;
                }
                Target::Raft(_) => {
                    dup_rows(db, "raft_vertex", "raft", id0, &[("raft", n)])?;
                }
                Target::BeamSystem(_) => {
                    dup_rows(db, "beam_system_vertex", "sys", id0, &[("sys", n)])?;
                }
                Target::Roof(_) => {
                    dup_rows(db, "roof_vertex", "roof", id0, &[("roof", n)])?;
                    dup_rows(db, "skylight", "roof", id0, &[("roof", n)])?;
                }
                Target::Shaft(_) => {
                    dup_rows(db, "shaft_vertex", "shaft", id0, &[("shaft", n)])?;
                }
                Target::Mass(_) => {
                    dup_rows(db, "mass_paint", "mass", id0, &[("mass", n)])?;
                    // hosted walls copied in this batch belong to the copied mass
                    for (w, nw) in &map.walls {
                        db.execute(
                            "INSERT OR REPLACE INTO mass_host(kind,ref,mass,face,role,level,sig,orphan)                              SELECT kind,?3,?1,face,role,level,sig,orphan FROM mass_host                              WHERE kind='wall' AND ref=?2 AND mass=?4",
                            params![n, w, nw, id0],
                        )?;
                    }
                }
                Target::Topo(_) => {
                    for t in ["topo_point", "topo_region", "topo_pad"] {
                        dup_rows(db, t, "topo", id0, &[("topo", n)])?;
                    }
                }
                Target::Zone(_) => {
                    // a room is in one zone only: the copy gets copies of the rooms
                    for r in crate::zones::rooms_of(db, id0)? {
                        let nr = dup_rows(db, "room", "id", r, &[])?[0].1;
                        db.execute(
                            "INSERT INTO zone_room(room,zone) VALUES (?1,?2)",
                            params![nr, n],
                        )?;
                    }
                }
                _ => {}
            }
            if matches!(
                t,
                Target::Mesh(_)
                    | Target::Column(_)
                    | Target::Beam(_)
                    | Target::MepRun(_)
                    | Target::Ceiling(_)
            ) {
                // imported properties go along with the copy
                db.execute(
                    "INSERT INTO prop(kind,ref,key,value,unit) \n                     SELECT kind,?2,key,value,unit FROM prop WHERE kind=?3 AND ref=?1",
                    params![id0, n, table],
                )?;
            }
            if hosted {
                // the copy is placed free, then re-hosted on the copied host
                crate::struct_xf::detach(db, t, n)?;
                crate::datum_xf::detach(db, t, n)?;
            }
            n
        } else if let (Target::Mesh(m), true) = (t, crate::meshes::exact_inverse(xf.m)) {
            // the body is not snapshot: undo re-applies the inverse transform; a turn off the
            // axes does not round-trip exactly, so it snapshots the body instead
            let (sql, args) = crate::meshes::xf_inverse(m, xf.m, xf.t, 0.0)?;
            s.push_front(&sql, args);
            id0
        } else {
            save(db, s, t)?;
            id0
        };
        let nt = match t {
            Target::Wall(_) => Target::Wall(id),
            Target::Opening(_) => Target::Opening(id),
            Target::Curtain(_) => Target::Curtain(id),
            Target::Slab(_) => Target::Slab(id),
            Target::Room(_) => Target::Room(id),
            Target::RoomSep(_) => Target::RoomSep(id),
            Target::View(_) => Target::View(id),
            Target::Dim(_) => Target::Dim(id),
            Target::Component(_) => Target::Component(id),
            Target::MepRun(_) => Target::MepRun(id),
            Target::Solid(_) => Target::Solid(id),
            Target::Mesh(_) => Target::Mesh(id),
            Target::Column(_) => Target::Column(id),
            Target::Beam(_) => Target::Beam(id),
            Target::Ceiling(_) => Target::Ceiling(id),
            Target::Ramp(_) => Target::Ramp(id),
            Target::Roof(_) => Target::Roof(id),
            Target::Shaft(_) => Target::Shaft(id),
            Target::Grid(_) => Target::Grid(id),
            Target::RefPlane(_) => Target::RefPlane(id),
            Target::Footing(_) => Target::Footing(id),
            Target::StripFooting(_) => Target::StripFooting(id),
            Target::Raft(_) => Target::Raft(id),
            Target::Brace(_) => Target::Brace(id),
            Target::Truss(_) => Target::Truss(id),
            Target::BeamSystem(_) => Target::BeamSystem(id),
            Target::Mass(_) => Target::Mass(id),
            Target::Topo(_) => Target::Topo(id),
            Target::Zone(_) => Target::Zone(id),
            Target::Stair(_) => Target::Stair(id),
            Target::Railing(_) => Target::Railing(id),
            Target::Anno(_) => Target::Anno(id),
        };
        if matches!(nt, Target::Slab(_) | Target::Roof(_) | Target::Ceiling(_) | Target::Shaft(_)) {
            sketch_along(db, s, nt, (id0, copy), &xf)?;
        }
        if let Target::Mass(m) = nt {
            // the form history knows a shift only; hosted elements follow it in this batch
            if xf.m != [[1.0, 0.0], [0.0, 1.0]] {
                return me(ModifyError::Unsupported("turning or mirroring a mass", nt));
            }
            s.push(crate::mass::shift_in(db, m, (xf.t.0, xf.t.1, 0.0))?);
            shifted.push(m);
        } else {
            transform(db, nt, xf, &map)?;
        }
        if let (true, Target::Room(r)) = (copy, nt) {
            crate::rooms::renumber_copy(db, r)?;
        }
        if copy && hosted {
            crate::struct_xf::rehost(db, t, nt, &map.walls, &map.cols, &map.beams)?;
            crate::datum_xf::rehost(db, t, nt, &map.hosts, xf.mirrored())?;
        }
        if copy {
            out.push(nt);
            let ((table, old), (_, new)) = (table_of(t), table_of(nt));
            loaded.push((table, old, new));
        }
    }
    if copy {
        s.watermark(db, "load")?;
        crate::floor_loads::copy(db, &loaded)?;
    }
    if !shifted.is_empty() {
        s.push(crate::mass::follow_shifted(db, &shifted)?);
    }
    // spline walls: the exact axis follows its pieces and the chain is refitted on it
    for (sid, ps) in &splines {
        let rows: Vec<i64> = if copy {
            ps.iter()
                .map(|w| map.walls.get(w).copied().ok_or(Error::Modify(ModifyError::NotFound(Target::Wall(*w)))))
                .collect::<Result<_, _>>()?
        } else {
            ps.clone()
        };
        let (_, now, inv) = crate::wall_spline::follow_xf(db, *sid, &rows, xf.m, xf.t, copy)?;
        if copy {
            out.retain(|t| !matches!(t, Target::Wall(w) if rows.contains(w)));
            out.extend(now.into_iter().map(Target::Wall));
        } else {
            s.push_first(inv);
        }
    }
    crate::datum_xf::settle(db, s, &ts, &fol, xf.mirrored(), copy)?;
    // wall tops under roofs: only the walls this edit can reach, not the whole model
    let moved: &[Target] = if copy { &out } else { &ts };
    let pick = |f: fn(&Target) -> Option<i64>| moved.iter().filter_map(f).collect::<Vec<i64>>();
    let (ws, rs) = (pick(|t| if let Target::Wall(w) = t { Some(*w) } else { None }), pick(|t| if let Target::Roof(r) = t { Some(*r) } else { None }));
    crate::roof_auto::retrim_after_xf(db, s, &ws, &rs)?;
    Ok(out)
}

/// Mirror only re-places a member: a measured (poly) section must be symmetric about the axis
/// the mirror flips (beam: lateral `u`, column: local `v`), or an L angle keeps its flange on
/// the wrong side. `table` is "col" or "beam".
fn mirrorable(db: &Connection, table: &str, id: i64, flip_u: bool) -> Result<(), Error> {
    let shape: String = db.query_row(
        &format!("SELECT t.shape FROM {table} x JOIN member_type t ON t.id=x.mtype WHERE x.id=?1"),
        [id],
        |r| r.get(0),
    )?;
    let Some(ddc_geom::member::Shape::Poly(p)) = ddc_geom::member::Shape::parse(&shape) else {
        return Ok(());
    };
    let f = |q: (f64, f64)| if flip_u { (-q.0, q.1) } else { (q.0, -q.1) };
    let sym = p.iter().all(|&q| {
        let m = f(q);
        p.iter()
            .any(|r| (r.0 - m.0).abs() < 1e-6 && (r.1 - m.1).abs() < 1e-6)
    });
    if sym {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "{table} {id}: mirror of an asymmetric measured section is not supported"
        )))
    }
}

/// The host's sketch goes where the host goes, so «Edit boundary» opens at the new place.
fn sketch_along(db: &Connection, s: &mut Snapshots, t: Target, (from, copy): (i64, bool), xf: &Xf) -> Result<(), Error> {
    crate::sketch::ensure(db)?;
    let (kind, id) = table_of(t);
    if xf.mirrored() && matches!(kind, "slab" | "ceiling") {
        // the host is not turned yet: ring sizes are read before the links are renumbered
        let rings: Vec<usize> = {
            let mut st = db.prepare(&format!("SELECT count(*) FROM {kind}_vertex WHERE {kind}=?1 GROUP BY ring ORDER BY ring"))?;
            let v = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        if !copy {
            let inv = crate::boundary_link::reverse_edges(db, crate::ops::Inv::default(), kind, id, &rings)?;
            s.push(inv);
        }
    }
    let text: Option<String> = db
        .query_row("SELECT data FROM sketch WHERE host_kind=?1 AND host=?2", params![kind, from], |r| r.get(0))
        .optional()?;
    let Some(text) = text else { return Ok(()) };
    if copy {
        s.watermark(db, "sketch")?;
    } else {
        s.save(db, "sketch", "host", id)?;
    }
    let mut sk = crate::sketch::parse_sketch(&text)?;
    for c in &mut sk.curves {
        xf.curve(c);
    }
    db.execute(
        "INSERT OR REPLACE INTO sketch(host_kind, host, data) VALUES (?1, ?2, ?3)",
        params![kind, id, crate::sketch::sketch_text(&sk)],
    )?;
    Ok(())
}

fn transform(db: &Connection, t: Target, xf: Xf, map: &Remap) -> Result<(), Error> {
    let mir = xf.mirrored();
    match t {
        Target::Wall(id) => {
            let w = wall_row(db, id)?;
            let (a, b) = (xf.p(w.a), xf.p(w.b));
            if xf.scales() {
                return scale_wall(db, id, &w, (a, b), xf.k);
            }
            if !mir {
                db.execute(
                    "UPDATE wall SET ax=?2,ay=?3,bx=?4,by=?5 WHERE id=?1",
                    params![id, a.0, a.1, b.0, b.1],
                )?;
                return Ok(());
            }
            // A mirror swaps the ends: layers stay on the same side of the direction,
            // and the arc sign is kept (reflection and direction reversal give two minuses).
            let l = axis_len(&w, t)?;
            let top: Option<String> =
                db.query_row("SELECT top_profile FROM wall WHERE id=?1", [id], |r| {
                    r.get(0)
                })?;
            let top = top.as_deref().and_then(parse_top_profile).map(|p| {
                let mut q: Vec<P> = p.iter().map(|x| (l - x.0, x.1)).collect();
                q.reverse();
                top_profile_text(&q)
            });
            db.execute(
                "UPDATE wall SET ax=?2,ay=?3,bx=?4,by=?5,top_profile=?6 WHERE id=?1",
                params![id, b.0, b.1, a.0, a.1, top],
            )?;
            let prof: Option<String> = db
                .query_row("SELECT data FROM wall_profile WHERE wall=?1", [id], |r| r.get(0))
                .optional()?;
            if let Some(mut p) = prof.as_deref().map(crate::sketch::parse_profile).transpose()? {
                for ring in std::iter::once(&mut p.outer).chain(p.holes.iter_mut()) {
                    ring.iter_mut().for_each(|q| q.0 = l - q.0);
                    ring.reverse();
                }
                db.execute(
                    "UPDATE wall_profile SET data=?2 WHERE wall=?1",
                    params![id, crate::sketch::profile_text(&p)],
                )?;
            }
            db.execute(
                "UPDATE opening SET along=?2-along-width, swing_hinge=1-swing_hinge WHERE wall=?1",
                params![id, l],
            )?;
            // the wall's local frame is reflected: x → l − x, R(r)·Sᵐ → R(−r)·Sᵐ⁺¹
            db.execute(
                "UPDATE comp SET x=?2-x, rotation=-rotation, mirror=1-mirror WHERE host_wall=?1",
                params![id, l],
            )?;
        }
        Target::Opening(id) => {
            let (wall, along, width): (i64, f64, f64) = db.query_row(
                "SELECT wall,along,width FROM opening WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let w = wall_row(db, wall)?;
            if w.bulge != 0.0 {
                return me(ModifyError::Unsupported("move along arc", t));
            }
            let d = sub(w.b, w.a);
            let l = len(d);
            let u = unit(d);
            let (mut na, mut flip_hinge, mut flip_side) = (along + dot(xf.t, u), false, false);
            if xf.m != [[1.0, 0.0], [0.0, 1.0]] {
                // Alone, an opening stays in its wall: only a mirror along or across the wall
                // keeps it hosted. Across reverses the hand, along turns the swing side.
                if !mir || xf.scales() {
                    return me(ModifyError::Unsupported("rotate/scale without its wall", t));
                }
                let mu = xf.dir(u);
                let c = (along + width / 2.0, 0.0);
                let c2 = xf.p((w.a.0 + u.0 * c.0, w.a.1 + u.1 * c.0));
                let v = sub(c2, w.a);
                let (s, off) = (dot(v, u), u.0 * v.1 - u.1 * v.0);
                let (par, perp) = (dot(mu, u), u.0 * mu.1 - u.1 * mu.0);
                if off.abs() > EPS || (par.abs() < 1.0 - 1e-9 && perp.abs() < 1.0 - 1e-9) {
                    return me(ModifyError::Unsupported("mirror off its wall's line or normal", t));
                }
                na = s - width / 2.0;
                (flip_hinge, flip_side) = (par < 0.0, par > 0.0);
            }
            if na < -EPS || na + width > l + EPS {
                return me(ModifyError::OpeningOutside(id));
            }
            db.execute(
                "UPDATE opening SET along=?2, swing_hinge=(swing_hinge+?3)%2, swing_side=(swing_side+?4)%2 WHERE id=?1",
                params![id, na, flip_hinge as i64, flip_side as i64],
            )?;
            // the door stays the exact mirror image: along the wall a mirrored body, across the
            // wall axis mirrored and half turned
            let fill = match map.fills.get(&id) {
                Some(c) => Some(*c),
                None => fill_of(db, id)?,
            };
            if let Some(c) = fill {
                db.execute("UPDATE comp SET x=?2 WHERE id=?1", params![c, na + width / 2.0])?;
                crate::opening_comp::turn_fill(db, c, flip_hinge, flip_side)?;
            }
        }
        Target::Curtain(id) => {
            let (a, b): (P, P) = db.query_row(
                "SELECT ax,ay,bx,by FROM curtain_wall WHERE id=?1",
                [id],
                |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))),
            )?;
            let (a, b) = (xf.p(a), xf.p(b));
            // the mesh direction u is kept, so the arc and the opening side change sign
            let k = if mir { -1.0 } else { 1.0 };
            db.execute(
                "UPDATE curtain_wall SET ax=?2,ay=?3,bx=?4,by=?5,bulge=bulge*?6 WHERE id=?1",
                params![id, a.0, a.1, b.0, b.1, k],
            )?;
            if mir {
                db.execute(
                    "UPDATE curtain_panel SET swing_side=1-swing_side WHERE cw=?1",
                    [id],
                )?;
            }
        }
        Target::Slab(id) => {
            let mut rings = slab_rings(db, id)?;
            for r in &mut rings {
                for p in &mut r.1 {
                    *p = xf.p(*p);
                }
            }
            if mir {
                for r in &mut rings {
                    r.1.reverse(); // contour orientation is kept
                }
            }
            write_rings(db, id, &rings)?;
            let slope: Option<String> =
                db.query_row("SELECT slope FROM slab WHERE id=?1", [id], |r| r.get(0))?;
            if let Some(sl) = slope {
                let mut p = crate::parse_slope(&sl)?;
                let p0 = xf.p((p.p0.x, p.p0.y));
                let g = xf.dir((p.gx, p.gy));
                p.p0 = v2(p0.0, p0.1);
                p.gx = g.0;
                p.gy = g.1;
                db.execute(
                    "UPDATE slab SET slope=?2 WHERE id=?1",
                    params![id, crate::slope_text(&p)],
                )?;
            }
        }
        Target::Room(id) => {
            let p: P = db.query_row("SELECT px,py FROM room WHERE id=?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
            let p = xf.p(p);
            let ol: Option<String> =
                db.query_row("SELECT outline FROM room WHERE id=?1", [id], |r| r.get(0))?;
            let ol = ol
                .and_then(|s| serde_json::from_str::<Vec<P>>(&s).ok())
                .map(|v| {
                    let mut v: Vec<P> = v.into_iter().map(|q| xf.p(q)).collect();
                    if mir {
                        v.reverse();
                    }
                    serde_json::to_string(&v)
                })
                .transpose()?;
            db.execute(
                "UPDATE room SET px=?2,py=?3,outline=?4 WHERE id=?1",
                params![id, p.0, p.1, ol],
            )?;
        }
        Target::Ramp(id) => {
            let text: String =
                db.query_row("SELECT path FROM ramp WHERE id=?1", [id], |r| r.get(0))?;
            let path: Vec<P> = crate::ramps::parse_path(&text)
                .into_iter()
                .map(|q| xf.p(q))
                .collect();
            db.execute(
                "UPDATE ramp SET path=?2 WHERE id=?1",
                params![id, crate::ramps::path_text(&path)],
            )?;
        }
        Target::Footing(_)
        | Target::StripFooting(_)
        | Target::Raft(_)
        | Target::Brace(_)
        | Target::Truss(_)
        | Target::BeamSystem(_) => {
            crate::struct_xf::transform(db, t, &|q| xf.p(q), &|q| xf.v(q), mir)?;
        }
        Target::Stair(_) | Target::Railing(_) | Target::Grid(_) | Target::RefPlane(_) => {
            crate::datum_xf::transform(db, t, &|q| xf.p(q), &|q| xf.v(q), mir)?;
        }
        Target::Roof(id) => {
            let s = crate::roofs::load(db, id)?;
            let arcs: i64 = db.query_row(
                "SELECT count(*) FROM roof_ext WHERE roof=?1 AND bulges<>'[]'",
                [id],
                |r| r.get(0),
            )?;
            if mir && arcs > 0 {
                return me(ModifyError::Unsupported("mirror of a roof with arc edges", t));
            }
            let mut new = crate::roof_xf::transformed(&s, &|q| xf.p(q), mir);
            if let crate::roofs::RoofKind::Extrusion { profile, depth, .. } = &mut new.kind {
                if xf.scales() {
                    // `u` runs along a -> b and the depth is a plan length; heights stay
                    profile.iter_mut().for_each(|p| p.0 *= xf.k);
                    *depth *= xf.k;
                }
            }
            crate::roofs::write(db, &new, Some(id))?;
            let sky: Vec<(i64, f64, f64)> = {
                let mut st = db.prepare("SELECT id,x,y FROM skylight WHERE roof=?1")?;
                let v = st
                    .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                v
            };
            for (k, x, y) in sky {
                let q = xf.p((x, y));
                db.execute("UPDATE skylight SET x=?2,y=?3 WHERE id=?1", params![k, q.0, q.1])?;
            }
            // walls hanging under the roof keep a valid profile; the batch snapshot restores them
            crate::roofs::reattach_soft(db, id, crate::ops::Inv::default())?;
        }
        Target::Mass(_) => {} // shifted in `apply`, which owns the undo snapshots
        Target::Topo(id) => {
            crate::topo::transform_in(db, id, &|q| xf.p(q), mir)?;
        }
        Target::Shaft(id) => crate::shafts::transform(db, id, &|q| xf.p(q))?,
        Target::Zone(id) => {
            for r in crate::zones::rooms_of(db, id)? {
                transform(db, Target::Room(r), xf, map)?;
            }
        }
        Target::RoomSep(id) | Target::View(id) => {
            let table = table_of(t).0;
            let (a, b): (P, P) = db.query_row(
                &format!("SELECT ax,ay,bx,by FROM {table} WHERE id=?1"),
                [id],
                |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))),
            )?;
            let (mut a, mut b) = (xf.p(a), xf.p(b));
            if mir && matches!(t, Target::View(_)) {
                std::mem::swap(&mut a, &mut b); // the view direction stays to the left of the line
            }
            db.execute(
                &format!("UPDATE {table} SET ax=?2,ay=?3,bx=?4,by=?5 WHERE id=?1"),
                params![id, a.0, a.1, b.0, b.1],
            )?;
        }
        Target::Component(id) => {
            let (x, y, rot, m, host): (f64, f64, f64, i64, Option<i64>) = db.query_row(
                "SELECT x,y,rotation,mirror,host_wall FROM comp WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            if let Some(w) = host {
                if xf.m != [[1.0, 0.0], [0.0, 1.0]] {
                    return me(ModifyError::Unsupported(
                        "rotate/mirror of a wall-hosted component",
                        t,
                    ));
                }
                let wr = wall_row(db, w)?;
                if wr.bulge != 0.0 {
                    return me(ModifyError::Unsupported("move along arc", t));
                }
                let u = unit(sub(wr.b, wr.a));
                let nx = x + dot(xf.t, u);
                if nx < -EPS || nx > len(sub(wr.b, wr.a)) + EPS {
                    return me(ModifyError::OffWall(w));
                }
                let ny = y + dot(xf.t, left(u));
                db.execute(
                    "UPDATE comp SET x=?2, y=?3 WHERE id=?1",
                    params![id, nx, ny],
                )?;
                return Ok(());
            }
            let p = xf.p((x, y));
            // L = M·R(rot)·Sᵐ; new reflection m' = m ⊕ det<0, R(rot') = L·Sᵐ'
            let k = if m != 0 { -1.0 } else { 1.0 };
            let col0 = xf.v((k * rot.cos(), k * rot.sin()));
            let nm = (m != 0) != mir;
            let k2 = if nm { -1.0 } else { 1.0 };
            let nr = (k2 * col0.1).atan2(k2 * col0.0);
            // a plan reflection S passes through the plan turn as S·T·S on the tilt
            let tilt: Option<String> = db.query_row("SELECT tilt FROM comp WHERE id=?1", [id], |r| r.get(0))?;
            let tilt = crate::components::tilt_parse(tilt).map(|q| match mir {
                true => [q[0], -q[1], -q[2], q[3]],
                false => q,
            });
            db.execute(
                "UPDATE comp SET x=?2, y=?3, rotation=?4, mirror=?5, tilt=?6 WHERE id=?1",
                params![id, p.0, p.1, nr, nm as i64, crate::components::tilt_text(tilt)],
            )?;
        }
        Target::Mesh(id) => crate::meshes::xf_mesh(db, id, xf.m, xf.t, 0.0)?,
        Target::Column(id) => {
            if mir {
                mirrorable(db, "col", id, false)?;
            }
            let (x, y, rot, tx, ty): (f64, f64, f64, Option<f64>, Option<f64>) = db.query_row(
                "SELECT x,y,rotation,tx,ty FROM col WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            let p = xf.p((x, y));
            let top = tx.zip(ty).map(|t| xf.p(t));
            let d = xf.v((rot.cos(), rot.sin()));
            db.execute(
                "UPDATE col SET x=?2,y=?3,rotation=?4,tx=?5,ty=?6 WHERE id=?1",
                params![
                    id,
                    p.0,
                    p.1,
                    d.1.atan2(d.0),
                    top.map(|t| t.0),
                    top.map(|t| t.1)
                ],
            )?;
        }
        Target::Beam(id) => {
            let (a, b): (P, P) =
                db.query_row("SELECT ax,ay,bx,by FROM beam WHERE id=?1", [id], |r| {
                    Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?)))
                })?;
            let (a, b) = (xf.p(a), xf.p(b));
            // reflection: the arc and the section rotation change sign
            if mir {
                mirrorable(db, "beam", id, true)?;
            }
            let k = if mir { -1.0 } else { 1.0 };
            db.execute(
                "UPDATE beam SET ax=?2,ay=?3,bx=?4,by=?5,bulge=bulge*?6,rotation=rotation*?6                  WHERE id=?1",
                params![id, a.0, a.1, b.0, b.1, k],
            )?;
        }
        Target::MepRun(id) => {
            let mut s = crate::mep::read_run(db, id)?;
            s.map_plan(xf.m, |p| xf.p(p));
            db.execute(
                "UPDATE mep_run SET points=?2,roll=?3 WHERE id=?1",
                params![id, crate::points_text(&s.points), s.roll],
            )?;
        }
        Target::Solid(id) => crate::solids::transform(db, id, xf.m, xf.t)?,
        Target::Ceiling(id) => {
            let rings = crate::shafts::ceiling_rings(db, id)?;
            db.execute("DELETE FROM ceiling_vertex WHERE ceiling=?1", [id])?;
            for (ri, r) in rings.iter().enumerate() {
                let mut r: Vec<P> = r.iter().map(|p| xf.p(*p)).collect();
                if mir {
                    r.reverse(); // contour orientation is kept
                }
                for (i, p) in r.iter().enumerate() {
                    db.execute(
                        "INSERT INTO ceiling_vertex(ceiling,ring,idx,x,y) VALUES (?1,?2,?3,?4,?5)",
                        params![id, ri as i64, i as i64, p.0, p.1],
                    )?;
                }
            }
        }
        Target::Dim(id) => {
            let (refs, dx, dy): (String, f64, f64) =
                db.query_row("SELECT refs,dx,dy FROM dim WHERE id=?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
            let mut rs = parse_refs(&refs)?;
            for r in &mut rs {
                remap_ref(r, &xf, map);
            }
            let d = xf.dir((dx, dy));
            let k = if mir { -1.0 } else { 1.0 };
            db.execute(
                "UPDATE dim SET refs=?2,dx=?3,dy=?4,side=side*?5 WHERE id=?1",
                params![id, refs_text(&rs), d.0, d.1, k],
            )?;
        }
        Target::Anno(id) => crate::annot_text::transform_row(db, id, xf.m, xf.t)?,
    }
    Ok(())
}

/// Scaled wall: ends and arc radius follow `k` (the bulge is scale free), hosted openings and
/// components keep their place along the axis in proportion; thickness, heights and opening
/// sizes stay, so an opening that no longer fits refuses the whole gesture.
fn scale_wall(db: &Connection, id: i64, w: &WallRow, (a, b): (P, P), k: f64) -> Result<(), Error> {
    let l = axis_len(w, Target::Wall(id))? * k;
    let top: Option<String> =
        db.query_row("SELECT top_profile FROM wall WHERE id=?1", [id], |r| r.get(0))?;
    let top = top.as_deref().and_then(parse_top_profile).map(|p| {
        let q: Vec<P> = p.iter().map(|x| (x.0 * k, x.1)).collect();
        top_profile_text(&q)
    });
    let ops: Vec<(i64, f64, f64)> = {
        let mut st = db.prepare("SELECT id,along,width FROM opening WHERE wall=?1")?;
        let v = st
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        v
    };
    for (o, along, width) in ops {
        let na = along * k;
        if na < -EPS || na + width > l + EPS {
            return me(ModifyError::OpeningOutside(o));
        }
        db.execute("UPDATE opening SET along=?2 WHERE id=?1", params![o, na])?;
    }
    db.execute("UPDATE comp SET x=x*?2 WHERE host_wall=?1", params![id, k])?;
    let prof: Option<String> = db
        .query_row("SELECT data FROM wall_profile WHERE wall=?1", [id], |r| r.get(0))
        .optional()?;
    if let Some(mut p) = prof.as_deref().map(crate::sketch::parse_profile).transpose()? {
        for q in std::iter::once(&mut p.outer).chain(p.holes.iter_mut()).flatten() {
            q.0 *= k;
        }
        db.execute(
            "UPDATE wall_profile SET data=?2 WHERE wall=?1",
            params![id, crate::sketch::profile_text(&p)],
        )?;
    }
    if top.is_some() {
        db.execute(
            "UPDATE wall SET ax=?2,ay=?3,bx=?4,by=?5,top_profile=?6 WHERE id=?1",
            params![id, a.0, a.1, b.0, b.1, top],
        )?;
    } else {
        db.execute(
            "UPDATE wall SET ax=?2,ay=?3,bx=?4,by=?5 WHERE id=?1",
            params![id, a.0, a.1, b.0, b.1],
        )?;
    }
    Ok(())
}

fn parse_refs(s: &str) -> Result<Vec<DimRef>, Error> {
    s.split(';')
        .filter(|x| !x.is_empty())
        .map(|x| parse_ref(x).ok_or_else(|| Error::Invalid(format!("bad dim ref {x}"))))
        .collect()
}

fn remap_ref(r: &mut DimRef, xf: &Xf, map: &Remap) {
    let w = |id: &mut i64| {
        if let Some(n) = map.walls.get(id) {
            *id = *n;
        }
    };
    match r {
        DimRef::Point(p) => *p = xf.p(*p),
        DimRef::WallEnd { wall, .. }
        | DimRef::AxisEnd { wall, .. }
        | DimRef::AxisLine { wall }
        | DimRef::ArcFace { wall, .. }
        | DimRef::WallLevel { wall, .. }
        | DimRef::GridAt { wall, .. } => w(wall),
        DimRef::OpeningEdge { opening, .. } => {
            if let Some(n) = map.openings.get(opening) {
                *opening = *n;
            }
        }
    }
}

fn write_rings(db: &Connection, slab: i64, rings: &[(i64, Vec<P>)]) -> Result<(), Error> {
    // the same vertices are not rewritten: a pinned slab would fail on a non-positional edit
    let same: Vec<Vec<P>> = rings.iter().map(|r| r.1.clone()).collect();
    if crate::slabs::rings(db, slab)? == same {
        return Ok(());
    }
    db.execute("DELETE FROM slab_vertex WHERE slab=?1", [slab])?;
    for (ring, pts) in rings {
        for (i, p) in pts.iter().enumerate() {
            db.execute(
                "INSERT INTO slab_vertex(slab,ring,idx,x,y) VALUES (?1,?2,?3,?4,?5)",
                params![slab, ring, i as i64, p.0, p.1],
            )?;
        }
    }
    Ok(())
}

fn wall_thickness(db: &Connection, id: i64) -> Result<(f64, f64), Error> {
    let (total, off0): (f64, Option<f64>) = db.query_row(
        "SELECT COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=wall.wtype),0), offset0 \
         FROM wall WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((total, off0.unwrap_or(total / 2.0)))
}

/// New end of a straight wall: moving the start changes the openings' `along` and the top profile.
fn set_end(db: &Connection, id: i64, end_b: bool, p: P) -> Result<(), Error> {
    crate::wall_spline::refuse_piece(db, id)?;
    let w = wall_row(db, id)?;
    let t = Target::Wall(id);
    let u = unit(sub(w.b, w.a));
    let (na, nb) = if end_b { (w.a, p) } else { (p, w.b) };
    let nl = dot(sub(nb, na), u);
    if nl < Tol::default().length {
        return me(ModifyError::Degenerate(t));
    }
    let shift = if end_b { 0.0 } else { dot(sub(p, w.a), u) };
    let mut st = db.prepare("SELECT id,along,width FROM opening WHERE wall=?1")?;
    let ops = st
        .query_map([id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, f64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (o, along, width) in ops {
        let na = along - shift;
        if na < -EPS || na + width > nl + EPS {
            return me(ModifyError::OpeningOutside(o));
        }
        db.execute("UPDATE opening SET along=?2 WHERE id=?1", params![o, na])?;
    }
    // components on a wall lie in its local frame: x is measured from the start
    let mut st = db.prepare("SELECT id,x FROM comp WHERE host_wall=?1")?;
    let comps = st
        .query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    for (c, x) in comps {
        let nx = x - shift;
        if !nx.is_finite() || nx < -EPS || nx > nl + EPS {
            return me(ModifyError::ComponentOutside(c));
        }
        db.execute("UPDATE comp SET x=?2 WHERE id=?1", params![c, nx])?;
    }
    if shift != 0.0 {
        let top: Option<String> =
            db.query_row("SELECT top_profile FROM wall WHERE id=?1", [id], |r| {
                r.get(0)
            })?;
        if let Some(p) = top.as_deref().and_then(parse_top_profile) {
            let q: Vec<P> = p.iter().map(|x| (x.0 - shift, x.1)).collect();
            db.execute(
                "UPDATE wall SET top_profile=?2 WHERE id=?1",
                params![id, top_profile_text(&q)],
            )?;
        }
    }
    db.execute(
        "UPDATE wall SET ax=?2,ay=?3,bx=?4,by=?5 WHERE id=?1",
        params![id, na.0, na.1, nb.0, nb.1],
    )?;
    Ok(())
}

fn straight(db: &Connection, id: i64, what: &'static str) -> Result<WallRow, Error> {
    let w = wall_row(db, id)?;
    if w.bulge != 0.0 {
        return me(ModifyError::Unsupported(what, Target::Wall(id)));
    }
    Ok(w)
}

/// End of the wall nearest to point `p` (true means end b).
fn near_end(w: &WallRow, p: P) -> bool {
    len(sub(w.b, p)) < len(sub(w.a, p))
}

/// An end of a wall that stays out of a move but touches a moved straight wall (an L or a T).
struct JoinedEnd {
    wall: i64,
    end_b: bool,
    /// The moved wall's axis before the move.
    host: (P, P),
    /// At an L corner, the moved wall and which of its ends (true: b) meets the joined end.
    corner: Option<(i64, bool)>,
}

/// Ends of unmoved straight walls on a moved straight wall: they follow it, as in the joins of
/// the plan. A pinned wall and an end whose join is not allowed stay where they are.
fn joined_ends(db: &Connection, ts: &[Target]) -> Result<Vec<JoinedEnd>, Error> {
    joined_ends_among(db, ts, |level, h, _, _| {
        let mut q = db.prepare_cached("SELECT id,ax,ay,bx,by FROM wall WHERE level=?1 AND id<>?2 AND abs(bulge)<1e-9")?;
        let rows = q
            .query_map(params![level, h], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?))))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    })
}

/// [`joined_ends`] among the straight walls that `others(level, wall, a, b)` gives for a moved wall.
fn joined_ends_among(
    db: &Connection,
    ts: &[Target],
    others: impl Fn(i64, i64, P, P) -> Result<Vec<Axis>, Error>,
) -> Result<Vec<JoinedEnd>, Error> {
    let moved: Vec<i64> = ts.iter().filter_map(|t| if let Target::Wall(i) = t { Some(*i) } else { None }).collect();
    if moved.is_empty() {
        return Ok(vec![]);
    }
    let join_table: bool = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='wall_join'",
        [],
        |r| r.get::<_, i64>(0),
    )? > 0;
    let pin_table: bool = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='el_pin'",
        [],
        |r| r.get::<_, i64>(0),
    )? > 0;
    let mut out: Vec<JoinedEnd> = vec![];
    for &h in &moved {
        let (level, a, b, bulge): (i64, P, P, f64) = db.query_row(
            "SELECT level,ax,ay,bx,by,bulge FROM wall WHERE id=?1",
            [h],
            |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?), r.get(5)?)),
        )?;
        if bulge.abs() > 1e-9 || len(sub(b, a)) < 1e-9 {
            continue;
        }
        for (n, na, nb) in others(level, h, a, b)? {
            if moved.contains(&n) {
                continue;
            }
            if pin_table {
                let pinned: i64 = db.query_row("SELECT count(*) FROM el_pin WHERE kind='wall' AND ref=?1", [n], |r| r.get(0))?;
                if pinned > 0 {
                    continue;
                }
            }
            for (end_b, p) in [(false, na), (true, nb)] {
                if out.iter().any(|j| j.wall == n && j.end_b == end_b) || seg_dist(p, a, b) > JOIN_TOL {
                    continue;
                }
                if join_table {
                    let allowed: Option<i64> = db
                        .query_row(
                            "SELECT allowed FROM wall_join WHERE wall=?1 AND end_=?2",
                            params![n, end_b as i64],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if allowed == Some(0) {
                        continue;
                    }
                }
                let corner = if len(sub(p, a)) <= JOIN_TOL {
                    Some((h, false))
                } else if len(sub(p, b)) <= JOIN_TOL {
                    Some((h, true))
                } else {
                    None
                };
                out.push(JoinedEnd { wall: n, end_b, host: (a, b), corner });
            }
        }
    }
    Ok(out)
}

/// How near a wall end must lie to a moved wall's axis to count as joined to it, metres.
const JOIN_TOL: f64 = 1e-4;

fn seg_dist(p: P, a: P, b: P) -> f64 {
    let d = sub(b, a);
    let t = (dot(sub(p, a), d) / dot(d, d)).clamp(0.0, 1.0);
    len(sub(p, add(a, scale(d, t))))
}

/// Each joined end goes to where its wall's line meets the moved axis (a collinear one moves
/// with it); openings keep their place on the plan. A wall left without length is refused.
fn drag_joined(db: &Connection, s: &mut Snapshots, joined: &[JoinedEnd], v: P) -> Result<(), Error> {
    let mut axes = HashMap::new();
    for j in joined {
        for w in std::iter::once(j.wall).chain(j.corner.map(|c| c.0)) {
            let r = wall_row(db, w)?;
            axes.entry(w).or_insert((r.a, r.b));
        }
    }
    for (wall, end_b, np) in follow_ends(&mut axes, joined, v)? {
        drag_end(db, s, wall, end_b, np)?;
    }
    Ok(())
}

/// The new ends of the joined walls, in order; `axes` holds the current axis of every wall in
/// `joined` (moved walls already moved) and is updated as the ends go. Shared by the move and
/// its live preview, so the plan shows during a drag what the release writes.
fn follow_ends(axes: &mut HashMap<i64, (P, P)>, joined: &[JoinedEnd], v: P) -> Result<Vec<(i64, bool, P)>, Error> {
    let short = |w: i64| Error::Invalid(format!("wall {w}: the move would leave it without length"));
    let mut out = vec![];
    for j in joined {
        let (wa, wb) = *axes.get(&j.wall).ok_or(Error::Modify(ModifyError::NotFound(Target::Wall(j.wall))))?;
        let (p, q) = if j.end_b { (wb, wa) } else { (wa, wb) };
        let (ha, hb) = (add(j.host.0, v), add(j.host.1, v));
        let (dn, dh) = (sub(p, q), sub(hb, ha));
        let c = cross(dn, dh);
        // a slide along its own axis leaves the corner where it is: the wall travels the whole way and the other wall stays
        if c.abs() >= 1e-9 * len(dn) * len(dh) && cross(dh, v).abs() < 1e-9 * len(dh) * len(v).max(1.0) {
            continue;
        }
        let np = if c.abs() < 1e-9 * len(dn) * len(dh) {
            add(p, v)
        } else {
            let t = cross(sub(ha, q), dh) / c;
            add(q, scale(dn, t))
        };
        if len(sub(np, q)) < 1e-3 {
            return Err(short(j.wall));
        }
        put_end(axes, j.wall, j.end_b, np);
        out.push((j.wall, j.end_b, np));
        // the moved wall's own end goes to the same corner, so the L stays closed
        if let Some((h, hb)) = j.corner {
            let (a, b) = *axes.get(&h).ok_or(Error::Modify(ModifyError::NotFound(Target::Wall(h))))?;
            if len(sub(np, if hb { a } else { b })) < 1e-3 {
                return Err(short(h));
            }
            put_end(axes, h, hb, np);
            out.push((h, hb, np));
        }
    }
    Ok(out)
}

fn put_end(axes: &mut HashMap<i64, (P, P)>, wall: i64, end_b: bool, p: P) {
    if let Some(e) = axes.get_mut(&wall) {
        if end_b {
            e.1 = p;
        } else {
            e.0 = p;
        }
    }
}

/// Puts one end of a wall at `np`; openings keep their place on the plan.
fn drag_end(db: &Connection, s: &mut Snapshots, wall: i64, end_b: bool, np: P) -> Result<(), Error> {
    let w = wall_row(db, wall)?;
    save(db, s, Target::Wall(wall))?;
    if end_b {
        db.execute("UPDATE wall SET bx=?2,by=?3 WHERE id=?1", params![wall, np.0, np.1])?;
    } else {
        db.execute("UPDATE wall SET ax=?2,ay=?3 WHERE id=?1", params![wall, np.0, np.1])?;
        // along runs from the start: a moved start keeps the openings where they stand
        let shift = dot(sub(np, w.a), unit(sub(w.b, w.a)));
        db.execute("UPDATE opening SET along=along-?2 WHERE wall=?1", params![wall, shift])?;
    }
    Ok(())
}

/// Why a wall at a pulled corner stayed where it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stayed {
    Pinned,
    JoinOff,
    /// Its new length would cut a hosted opening or leave no wall.
    NoRoom,
    /// Its start would move under a pinned opening or hosted element.
    PinnedHosted,
    /// A curved wall is neither lengthened nor turned to the new end.
    Curved,
}

thread_local! {
    static LEFT_OPEN: std::cell::RefCell<Vec<(i64, Stayed)>> = const { std::cell::RefCell::new(vec![]) };
}

/// Walls left with an open corner by wall moves and reshapes since the last take on this thread.
pub fn take_left_open() -> Vec<(i64, Stayed)> {
    let mut v = LEFT_OPEN.with(|l| std::mem::take(&mut *l.borrow_mut()));
    // a drafted step runs more than once
    let mut seen = std::collections::HashSet::new();
    v.retain(|x| seen.insert(x.0));
    v
}

thread_local! {
    static MOVED_ALONG: std::cell::RefCell<std::collections::BTreeSet<i64>> = const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

/// Walls that wall moves and reshapes took along on this thread since the last take.
pub fn take_moved_along() -> Vec<i64> {
    MOVED_ALONG.with(|l| std::mem::take(&mut *l.borrow_mut())).into_iter().collect()
}

/// The walls of `axes` that get another axis, without those the caller named itself.
fn taken_along(db: &Connection, axes: &[(i64, P, P)], own: &[i64]) -> Result<Vec<i64>, Error> {
    let mut out = vec![];
    for &(id, a, b) in axes.iter().filter(|x| !own.contains(&x.0)) {
        let w = wall_row(db, id)?;
        if len(sub(a, w.a)) > 1e-9 || len(sub(b, w.b)) > 1e-9 {
            out.push(id);
        }
    }
    Ok(out)
}

fn note_along(v: &[i64]) {
    MOVED_ALONG.with(|l| l.borrow_mut().extend(v));
}

fn note_left(v: &[(i64, Stayed)]) {
    LEFT_OPEN.with(|l| l.borrow_mut().extend_from_slice(v));
}

fn pinned(db: &Connection, kind: &str, id: i64) -> Result<bool, Error> {
    let table: i64 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='el_pin'", [], |r| r.get(0))?;
    Ok(table > 0 && crate::groups::is_pinned_in(db, kind, id)?)
}

type Row = (i64, P, P, f64);

fn level_walls(db: &Connection, level: i64) -> Result<Vec<Row>, Error> {
    let mut st = db.prepare_cached("SELECT id,ax,ay,bx,by,bulge FROM wall WHERE level=?1 ORDER BY id")?;
    let rows = st
        .query_map([level], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?), r.get(5)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// Walls with an end on one of the walls about to change that the new axes `new` leave behind
/// because they may not follow: pinned, join disallowed or a piece of a spline wall. Read before
/// the change is written; shared by the whole-wall move and the pulled end.
fn left_behind(db: &Connection, new: &[(i64, P, P)]) -> Result<Vec<(i64, Stayed)>, Error> {
    let on = |p: P, a: P, b: P| len(sub(b, a)) > 1e-9 && seg_dist(p, a, b) <= JOIN_TOL;
    let changed: std::collections::HashSet<i64> = new.iter().map(|x| x.0).collect();
    let mut levels: HashMap<i64, Vec<Row>> = HashMap::new();
    let mut old: HashMap<i64, Vec<(P, P)>> = HashMap::new();
    for x in new {
        let level: i64 = db.query_row("SELECT level FROM wall WHERE id=?1", [x.0], |r| r.get(0))?;
        let w = wall_row(db, x.0)?;
        old.entry(level).or_default().push((w.a, w.b));
        if let std::collections::hash_map::Entry::Vacant(e) = levels.entry(level) {
            e.insert(level_walls(db, level)?);
        }
    }
    let mut out: Vec<(i64, Stayed)> = vec![];
    for (level, was) in &old {
        let walls = &levels[level];
        for &(n, na, nb, bulge) in walls.iter().filter(|o| !changed.contains(&o.0)) {
            for (end_b, p) in [(false, na), (true, nb)] {
                if out.iter().any(|x| x.0 == n) || !was.iter().any(|&(a, b)| on(p, a, b)) || new.iter().any(|x| on(p, x.1, x.2)) {
                    continue;
                }
                // the two halves of a wall running through a node never move
                let through = walls.iter().any(|o| {
                    o.0 != n
                        && !changed.contains(&o.0)
                        && (len(sub(o.1, p)) <= JOIN_TOL || len(sub(o.2, p)) <= JOIN_TOL)
                        && cross(unit(sub(nb, na)), unit(sub(o.2, o.1))).abs() < 1e-6
                });
                let spline = crate::wall_spline::refuse_piece(db, n).is_err();
                if through || (bulge.abs() > 1e-9 && !spline) {
                    continue;
                }
                if pinned(db, "wall", n)? {
                    out.push((n, Stayed::Pinned));
                } else if spline || join_off(db, n, end_b)? {
                    out.push((n, Stayed::JoinOff));
                }
            }
        }
    }
    out.sort_unstable_by_key(|x| x.0);
    Ok(out)
}

/// What pulling the ends of a wall does to the walls joined to it.
struct Reshape {
    /// New axes, the pulled wall first.
    axes: Vec<(i64, P, P)>,
    stayed: Vec<(i64, Stayed)>,
}

/// An end of another wall at the pulled corner.
struct Met {
    wall: i64,
    end_b: bool,
    a: P,
    b: P,
}

fn join_off(db: &Connection, wall: i64, end_b: bool) -> Result<bool, Error> {
    let table: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='wall_join'",
        [],
        |r| r.get(0),
    )?;
    if table == 0 {
        return Ok(false);
    }
    let allowed: Option<i64> = db
        .query_row("SELECT allowed FROM wall_join WHERE wall=?1 AND end_=?2", params![wall, end_b as i64], |r| r.get(0))
        .optional()?;
    Ok(allowed == Some(0))
}

/// What keeps the wall from taking the axis `na`-`nb`: an opening or hosted element left outside
/// it, or a pinned one whose position along the wall would have to be rewritten.
fn blocked(db: &Connection, wall: i64, na: P, nb: P) -> Result<Option<Stayed>, Error> {
    let w = wall_row(db, wall)?;
    let (shift, l) = (dot(sub(na, w.a), unit(sub(w.b, w.a))), len(sub(nb, na)));
    let n: i64 = db.query_row(
        "SELECT (SELECT count(*) FROM opening WHERE wall=?1 AND (along-?2 < -1e-6 OR along-?2+width > ?3+1e-6)) \
         + (SELECT count(*) FROM comp WHERE host_wall=?1 AND (x-?2 < -1e-6 OR x-?2 > ?3+1e-6))",
        params![wall, shift, l],
        |r| r.get(0),
    )?;
    if n > 0 {
        return Ok(Some(Stayed::NoRoom));
    }
    if shift.abs() > 1e-9 {
        for (kind, sql) in [("opening", "SELECT id FROM opening WHERE wall=?1"), ("comp", "SELECT id FROM comp WHERE host_wall=?1")] {
            let mut st = db.prepare_cached(sql)?;
            let ids: Vec<i64> = st.query_map([wall], |r| r.get(0))?.collect::<Result<_, _>>()?;
            for id in ids {
                if pinned(db, kind, id)? {
                    return Ok(Some(Stayed::PinnedHosted));
                }
            }
        }
    }
    Ok(None)
}

/// A free straight neighbour at a pulled corner keeps its direction: its line goes through the new
/// corner (walls joined to it follow as for a move) and its end is lengthened or shortened there.
/// The second half of a wall running through the node never moves.
fn plan_reshape(m: &Model, id: i64, a: (f64, f64), b: (f64, f64)) -> Result<Reshape, Error> {
    wall_row(&m.db, id)?;
    let walls = m.walls_around(id)?;
    let mut fixed = std::collections::BTreeSet::new();
    loop {
        let mut out = plan_with((&m.db, &walls), id, a, b, &fixed)?;
        // a wall that is named stays whole: planned again without moving it by its other end
        let torn: Vec<i64> = out.stayed.iter().map(|x| x.0).filter(|w| out.axes.iter().any(|x| x.0 == *w)).collect();
        if torn.is_empty() {
            // a wall between both corners is named once, with the first reason
            let mut seen = std::collections::HashSet::new();
            out.stayed.retain(|x| seen.insert(x.0));
            return Ok(out);
        }
        fixed.extend(torn);
    }
}

fn put_axes(axes: &[(i64, P, P)], plan: &[(i64, P, P)]) -> Vec<(i64, P, P)> {
    let mut next = axes.to_vec();
    for x in plan {
        match next.iter_mut().find(|y| y.0 == x.0) {
            Some(y) => *y = *x,
            None => next.push(*x),
        }
    }
    next
}

/// The rules for every wall that follows a pull, checked on the whole plan `next` (the pulled wall
/// first) before the walls of `plan` are taken into it: none of `fixed` moves, no wall turns back
/// on itself, none comes off the body of a wall that stays, and a door or a hosted element keeps
/// its side of every wall that ends on its host.
fn may_follow(
    (db, walls): (&Connection, &Around),
    next: &[Axis],
    plan: &[Axis],
    fixed: &std::collections::BTreeSet<i64>,
) -> Result<bool, Error> {
    if plan.iter().any(|x| fixed.contains(&x.0)) {
        return Ok(false);
    }
    let new = |id: i64| next.iter().find(|x| x.0 == id).copied();
    let near = |p: P, w: &Axis| seg_dist(p, w.1, w.2) <= JOIN_TOL;
    let corner = |p: P, w: &Axis| len(sub(p, w.1)) <= JOIN_TOL || len(sub(p, w.2)) <= JOIN_TOL;
    let ends = |w: &Axis, n: &Axis| [(w.1, n.1), (w.2, n.2)];
    let moved: Vec<Axis> = next.iter().filter_map(|x| walls.wall(x.0)).collect();
    for w in moved.iter().filter(|w| plan.iter().any(|x| x.0 == w.0)) {
        let Some(n) = new(w.0) else { continue };
        if len(sub(n.2, n.1)) < 1e-3 || dot(sub(n.2, n.1), sub(w.2, w.1)) <= 0.0 {
            return Ok(false);
        }
        for (was, now) in ends(w, &n) {
            let stood = walls.all(was, was).iter().any(|o| o.0 != w.0 && new(o.0).is_none() && near(was, o) && !corner(was, o));
            if stood && !walls.planned(next, now, now).iter().any(|o| o.0 != w.0 && near(now, o)) {
                return Ok(false);
            }
        }
    }
    // a host that moves with every wall on it, a host that stays with the walls that move on it
    let mut hosts: Vec<(Axis, Vec<Axis>)> = vec![];
    for w in &moved {
        hosts.push((*w, walls.all(w.1, w.2)));
        for p in [w.1, w.2] {
            for h in walls.all(p, p) {
                if new(h.0).is_none() && !hosts.iter().any(|x| x.0 .0 == h.0) {
                    hosts.push((h, moved.clone()));
                }
            }
        }
    }
    for (h, others) in &hosts {
        let host = new(h.0).unwrap_or(*h);
        let pulled = next.first().is_some_and(|x| x.0 == h.0);
        // doors of the pulled wall keep their distance from its start, so they go with the start
        if len(sub(host.2, host.1)) < 1e-3 || pulled && len(sub(host.1, h.1)) > 1e-9 {
            continue;
        }
        let (u, v) = (unit(sub(h.2, h.1)), unit(sub(host.2, host.1)));
        let mut feet: Vec<(f64, f64)> = vec![];
        for o in others.iter().filter(|o| o.0 != h.0) {
            for (was, now) in ends(o, &new(o.0).unwrap_or(*o)) {
                if near(was, h) && near(now, &host) {
                    feet.push((dot(sub(was, h.1), u), dot(sub(now, host.1), v)));
                }
            }
        }
        if feet.is_empty() {
            continue;
        }
        // doors and hosted elements of the other walls keep their place on the plan
        let shift = if pulled { 0.0 } else { dot(sub(host.1, h.1), u) };
        let mut st = db.prepare_cached(
            "SELECT along, along+width FROM opening WHERE wall=?1 UNION ALL SELECT x, x FROM comp WHERE host_wall=?1",
        )?;
        let held: Vec<(f64, f64)> = st.query_map([h.0], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        for (s, e) in held {
            let crossed = |&(was, now): &(f64, f64)| {
                // a wall that ends right at an element is on neither side of it
                let at = e - s <= JOIN_TOL && (was - s).abs() <= JOIN_TOL;
                !at && (was <= s + JOIN_TOL && now > s - shift + JOIN_TOL || was >= e - JOIN_TOL && now < e - shift - JOIN_TOL)
            };
            if feet.iter().any(crossed) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn plan_with(
    (db, walls): (&Connection, &Around),
    id: i64,
    a: (f64, f64),
    b: (f64, f64),
    fixed: &std::collections::BTreeSet<i64>,
) -> Result<Reshape, Error> {
    let w = wall_row(db, id)?;
    let at = |p: P, q: P| len(sub(p, q)) <= JOIN_TOL;
    let mut out = Reshape { axes: vec![(id, a, b)], stayed: vec![] };
    for (end_b, p, q) in [(false, w.a, a), (true, w.b, b)] {
        let d = sub(q, p);
        if len(d) < 1e-9 {
            continue;
        }
        let node: Vec<Met> = walls
            .others(p, p)
            .into_iter()
            .filter(|o| at(o.1, p) || at(o.2, p))
            .map(|(wall, a, b)| Met { wall, end_b: at(b, p), a, b })
            .collect();
        for m in &node {
            let u = unit(sub(m.b, m.a));
            let through = node.iter().any(|o| o.wall != m.wall && cross(u, unit(sub(o.b, o.a))).abs() < 1e-6);
            if through || crate::wall_spline::refuse_piece(db, m.wall).is_err() {
                continue;
            }
            let shift = sub(d, scale(u, dot(d, u)));
            let far = if m.end_b { m.a } else { m.b };
            if join_off(db, id, end_b)? || join_off(db, m.wall, m.end_b)? {
                out.stayed.push((m.wall, Stayed::JoinOff));
                continue;
            }
            if pinned(db, "wall", m.wall)? {
                out.stayed.push((m.wall, Stayed::Pinned));
                continue;
            }
            match neighbour_axes((db, walls), m, q, shift, far, &node, &out.axes)? {
                Ok(plan) => {
                    let next = put_axes(&out.axes, &plan);
                    if may_follow((db, walls), &next, &plan, fixed)? {
                        out.axes = next;
                    } else {
                        out.stayed.push((m.wall, Stayed::NoRoom));
                    }
                }
                Err(why) => out.stayed.push((m.wall, why)),
            }
        }
    }
    // walls ending on the pulled wall's body stay on it when it turns
    let tees = if w.bulge.abs() < 1e-9 { walls.others(w.a, w.b) } else { vec![] };
    for (n, na, nb) in tees {
        if out.axes.iter().any(|x| x.0 == n) {
            continue;
        }
        let (mut ea, mut eb) = (na, nb);
        for end_b in [false, true] {
            let (e, o) = if end_b { (nb, na) } else { (na, nb) };
            if seg_dist(e, w.a, w.b) > JOIN_TOL || at(e, w.a) || at(e, w.b) || join_off(db, n, end_b)? {
                continue;
            }
            let (dn, dh) = (sub(e, o), sub(b, a));
            let c = cross(dn, dh);
            if c.abs() < 1e-9 * len(dn) * len(dh) {
                continue;
            }
            let np = add(o, scale(dn, cross(sub(a, o), dh) / c));
            if len(sub(np, e)) < 1e-9 || seg_dist(np, a, b) > JOIN_TOL {
                continue;
            }
            if end_b {
                eb = np;
            } else {
                ea = np;
            }
        }
        if (ea, eb) == (na, nb) || crate::wall_spline::refuse_piece(db, n).is_err() {
            continue;
        }
        if pinned(db, "wall", n)? {
            out.stayed.push((n, Stayed::Pinned));
        } else if len(sub(eb, ea)) < 1e-3 {
            out.stayed.push((n, Stayed::NoRoom));
        } else if let Some(why) = blocked(db, n, ea, eb)? {
            out.stayed.push((n, why));
        } else {
            let plan = [(n, ea, eb)];
            let next = put_axes(&out.axes, &plan);
            if may_follow((db, walls), &next, &plan, fixed)? {
                out.axes = next;
            } else {
                out.stayed.push((n, Stayed::NoRoom));
            }
        }
    }
    // again while walls change: one checked early may have been changed by a later one
    for _ in 0..4 {
        let was = out.axes.clone();
        follow_feet((db, walls), fixed, &mut out)?;
        if out.axes == was {
            break;
        }
    }
    Ok(out)
}

/// Walls ending on the body of a wall in the plan whose foot its new axis no longer reaches. Where
/// the wall's own line meets the new axis it is lengthened or shortened to it; past the end of a
/// shortened wall it keeps its direction and travels to that end, like a neighbour at a corner.
fn follow_feet(
    (db, walls): (&Connection, &Around),
    fixed: &std::collections::BTreeSet<i64>,
    out: &mut Reshape,
) -> Result<(), Error> {
    let at = |p: P, q: P| len(sub(p, q)) <= JOIN_TOL;
    let now = |axes: &[(i64, P, P)], o: &(i64, P, P)| axes.iter().find(|x| x.0 == o.0).copied().unwrap_or(*o);
    let mut i = 0;
    // grows as walls follow; each wall is in it once
    while i < out.axes.len() {
        let (h, a, b) = out.axes[i];
        i += 1;
        let was = wall_row(db, h)?;
        if was.bulge.abs() > 1e-9 || len(sub(was.b, was.a)) < 1e-9 || len(sub(b, a)) < 1e-9 {
            continue;
        }
        let on_body = |p: P| seg_dist(p, was.a, was.b) <= JOIN_TOL && !at(p, was.a) && !at(p, was.b);
        // an arc cannot be lengthened or turned to the new end: it stays and is named
        for (n, na, nb) in walls.arcs(was.a, was.b) {
            let lost = [na, nb].into_iter().any(|e| {
                on_body(e)
                    && seg_dist(e, a, b) > JOIN_TOL
                    && !walls.planned(&out.axes, e, e).iter().any(|w| w.0 != h && seg_dist(e, w.1, w.2) <= JOIN_TOL)
            });
            if lost && !out.stayed.iter().any(|x| x.0 == n) {
                out.stayed.push((n, if pinned(db, "wall", n)? { Stayed::Pinned } else { Stayed::Curved }));
            }
        }
        // the one nearest to the new end first: it takes the place, not one from behind it
        let mut feet: Vec<(f64, Axis, bool)> = vec![];
        for n in walls.others(was.a, was.b).into_iter().filter(|o| o.0 != h) {
            for (end_b, foot) in [(false, n.1), (true, n.2)] {
                if on_body(foot) {
                    feet.push((seg_dist(foot, a, b), n, end_b));
                }
            }
        }
        feet.sort_by(|x, y| x.0.total_cmp(&y.0));
        for (_, n, end_b) in feet {
            let foot = if end_b { n.2 } else { n.1 };
            let (_, na, nb) = now(&out.axes, &n);
            let (e, o) = if end_b { (nb, na) } else { (na, nb) };
            if seg_dist(e, a, b) <= JOIN_TOL || out.stayed.iter().any(|x| x.0 == n.0) {
                continue;
            }
            let node: Vec<Met> = walls
                .others(foot, foot)
                .into_iter()
                .filter(|w| at(w.1, foot) || at(w.2, foot))
                .map(|(wall, a, b)| Met { wall, end_b: at(b, foot), a, b })
                .collect();
            // still held by another wall that runs on under the foot
            let held = walls.planned(&out.axes, e, e).iter().any(|w| {
                w.0 != h && w.0 != n.0 && !node.iter().any(|m| m.wall == w.0) && seg_dist(e, w.1, w.2) <= JOIN_TOL
            });
            if held {
                continue;
            }
            if crate::wall_spline::refuse_piece(db, n.0).is_err() || join_off(db, n.0, end_b)? {
                out.stayed.push((n.0, Stayed::JoinOff));
                continue;
            }
            if pinned(db, "wall", n.0)? {
                out.stayed.push((n.0, Stayed::Pinned));
                continue;
            }
            let (dn, dh) = (sub(e, o), sub(b, a));
            let c = cross(dn, dh);
            if c.abs() < 1e-9 * len(dn) * len(dh) {
                out.stayed.push((n.0, Stayed::NoRoom));
                continue;
            }
            let np = add(o, scale(dn, cross(sub(a, o), dh) / c));
            let planned = out.axes.iter().any(|x| x.0 == n.0);
            let plan = if seg_dist(np, a, b) <= JOIN_TOL {
                let (ea, eb) = if end_b { (na, np) } else { (np, nb) };
                if len(sub(np, o)) < 1e-3 || dot(sub(np, o), dn) <= 0.0 {
                    Err(Stayed::NoRoom)
                } else {
                    blocked(db, n.0, ea, eb)?.map_or(Ok(vec![(n.0, ea, eb)]), Err)
                }
            } else if planned {
                // it already travelled with its other end
                Err(Stayed::NoRoom)
            } else {
                let q = if len(sub(np, a)) < len(sub(np, b)) { a } else { b };
                let (d, u) = (sub(q, foot), unit(sub(n.2, n.1)));
                let m = Met { wall: n.0, end_b, a: n.1, b: n.2 };
                neighbour_axes((db, walls), &m, q, sub(d, scale(u, dot(d, u))), o, &node, &out.axes)?
            };
            let plan = match plan {
                Ok(p) => p,
                Err(why) => {
                    out.stayed.push((n.0, why));
                    continue;
                }
            };
            let next = put_axes(&out.axes, &plan);
            // its other end must not come off the wall it stands on
            let far = if end_b { plan[0].1 } else { plan[0].2 };
            let stands = |axes: &[(i64, P, P)], p: P| {
                walls.planned(axes, p, p).iter().any(|w| w.0 != n.0 && seg_dist(p, w.1, w.2) <= JOIN_TOL)
            };
            let comes_off = stands(&out.axes, o) && !stands(&next, far);
            let lands_in = plan.iter().any(|x| lies_on_another(x, &walls.planned(&next, x.1, x.2)));
            if comes_off || lands_in || !may_follow((db, walls), &next, &plan, fixed)? {
                out.stayed.push((n.0, Stayed::NoRoom));
            } else {
                out.axes = next;
            }
        }
    }
    Ok(())
}

/// Whether the new axis `x` would run inside another wall for more than a point.
fn lies_on_another(x: &Axis, walls: &[Axis]) -> bool {
    let (l, u) = (len(sub(x.2, x.1)), unit(sub(x.2, x.1)));
    walls.iter().filter(|o| o.0 != x.0).any(|&(_, a, b)| {
        let (da, db) = (sub(a, x.1), sub(b, x.1));
        if cross(u, da).abs() > JOIN_TOL || cross(u, db).abs() > JOIN_TOL {
            return false;
        }
        let (ta, tb) = (dot(u, da), dot(u, db));
        ta.max(tb).min(l) - ta.min(tb).max(0.0) > JOIN_TOL
    })
}

/// New axes of the neighbour `m` and of the walls that follow its shift, or why it stays.
fn neighbour_axes(
    (db, walls): (&Connection, &Around),
    m: &Met,
    q: P,
    shift: P,
    far: P,
    node: &[Met],
    planned: &[(i64, P, P)],
) -> Result<Result<Vec<(i64, P, P)>, Stayed>, Error> {
    // the other corner of the same pull may have moved a wall already
    let now = |w: i64, a: P, b: P| planned.iter().find(|x| x.0 == w).map_or((a, b), |x| (x.1, x.2));
    let pulled = planned[0].0;
    let mut axes: HashMap<i64, (P, P)> = HashMap::new();
    let (ma, mb) = now(m.wall, m.a, m.b);
    axes.insert(m.wall, (add(ma, shift), add(mb, shift)));
    let mut changed = vec![];
    if len(shift) > 1e-9 {
        let joined: Vec<JoinedEnd> = joined_ends_among(db, &[Target::Wall(m.wall)], |_, h, a, b| {
            let mut near = walls.all(a, b);
            near.retain(|w| w.0 != h);
            Ok(near)
        })?
        .into_iter()
        .filter(|j| j.wall != pulled && !node.iter().any(|o| o.wall == j.wall))
        .collect();
        for j in &joined {
            let r = wall_row(db, j.wall)?;
            axes.entry(j.wall).or_insert_with(|| now(j.wall, r.a, r.b));
        }
        match follow_ends(&mut axes, &joined, shift) {
            Ok(ends) => changed.extend(ends.into_iter().map(|e| e.0).filter(|&x| x != m.wall)),
            Err(_) => return Ok(Err(Stayed::NoRoom)),
        }
    }
    let (ma, mb) = axes[&m.wall];
    let kept = if m.end_b { ma } else { mb };
    let (na, nb) = if m.end_b { (kept, q) } else { (q, kept) };
    // turned back on itself or gone
    if len(sub(q, kept)) < 1e-3 || dot(sub(q, kept), sub(if m.end_b { m.b } else { m.a }, far)) <= 0.0 {
        return Ok(Err(Stayed::NoRoom));
    }
    let mut plan = vec![(m.wall, na, nb)];
    changed.sort_unstable();
    changed.dedup();
    for x in changed {
        let (xa, xb) = axes[&x];
        let r = wall_row(db, x)?;
        let (oa, ob) = now(x, r.a, r.b);
        // a wall dragged past its other end would turn round, its doors with it
        if dot(sub(xb, xa), sub(ob, oa)) <= 0.0 {
            return Ok(Err(Stayed::NoRoom));
        }
        plan.push((x, xa, xb));
    }
    for &(wall, a, b) in &plan {
        if let Some(why) = blocked(db, wall, a, b)? {
            return Ok(Err(why));
        }
    }
    Ok(Ok(plan))
}

impl Model {
    /// The ends of a wall put at `a` and `b`, the walls joined to them following (one operation).
    /// Returns the walls that stayed, their corner now open, and why.
    pub fn reshape_wall(&mut self, id: i64, a: (f64, f64), b: (f64, f64)) -> Result<Vec<(i64, Stayed)>, Error> {
        crate::wall_spline::refuse_piece(&self.db, id)?;
        let mut plan = plan_reshape(self, id, a, b)?;
        for x in left_behind(&self.db, &plan.axes)? {
            if !plan.stayed.iter().any(|s| s.0 == x.0) {
                plan.stayed.push(x);
            }
        }
        let ts: Vec<Target> = plan.axes.iter().map(|x| Target::Wall(x.0)).collect();
        let along = taken_along(&self.db, &plan.axes, &[id])?;
        let stayed = self.mep_follow("wall_axis", &ts, false, |m| m.write_reshape(id, plan))?;
        note_left(&stayed);
        note_along(&along);
        Ok(stayed)
    }

    fn write_reshape(&mut self, id: i64, plan: Reshape) -> Result<Vec<(i64, Stayed)>, Error> {
        self.op("wall_axis", |db| {
            let mut inv = Inv::default();
            let mut ids = vec![];
            for &(wall, na, nb) in &plan.axes {
                if wall != id {
                    // openings and hosted elements keep their place on the plan
                    let w = wall_row(db, wall)?;
                    let shift = dot(sub(na, w.a), unit(sub(w.b, w.a)));
                    if shift.abs() > 1e-9 {
                        inv = inv.restore(db, "opening", "wall", wall)?;
                        inv = inv.restore(db, "comp", "host_wall", wall)?;
                        db.execute("UPDATE opening SET along=along-?2 WHERE wall=?1", params![wall, shift])?;
                        db.execute("UPDATE comp SET x=x-?2 WHERE host_wall=?1", params![wall, shift])?;
                    }
                }
                inv = crate::walls::write_axis(db, inv, wall, na, nb)?;
                ids.push(wall);
            }
            let inv = inv.then(crate::constraints::propagate(db, &ids)?);
            Ok((plan.stayed, id, inv))
        })
    }

    /// The axes [`Self::reshape_wall`] would write, without writing: the drag preview.
    pub fn reshape_preview(&self, id: i64, a: (f64, f64), b: (f64, f64)) -> Result<Vec<(i64, P, P)>, Error> {
        Ok(plan_reshape(self, id, a, b)?.axes)
    }
}

impl Model {
    fn modify<T>(
        &mut self,
        kind: &str,
        f: impl FnOnce(&Connection, &mut Snapshots) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.batch_in(kind, &TABLES, |db, s| {
            let out = f(db, s)?;
            crate::constraints::verify(db)?;
            Ok(out)
        })
    }

    /// Move by vector `v`.
    pub fn move_elements(&mut self, ts: &[Target], v: P) -> Result<(), Error> {
        // a refused preview is a refused move: the move itself says why
        let own: Vec<i64> = ts.iter().filter_map(|t| if let Target::Wall(i) = t { Some(*i) } else { None }).collect();
        let (left, along) = match self.move_preview(ts, v) {
            Ok(axes) => (left_behind(&self.db, &axes)?, taken_along(&self.db, &axes, &own)?),
            Err(_) => (vec![], vec![]),
        };
        self.mep_follow("wall_move", ts, false, |m| {
            m.modify("wall_move", |db, s| {
                validate(db, ts)?;
                let joined = joined_ends(db, ts)?;
                apply(db, s, ts, Xf::translate(v), false)?;
                drag_joined(db, s, &joined, v)
            })
        })?;
        note_left(&left);
        note_along(&along);
        Ok(())
    }

    /// What `move_elements(ts, v)` would do to walls, without writing: the new axis of each
    /// moved straight wall and of each joined wall that follows it. Refused like the move.
    pub fn move_preview(&self, ts: &[Target], v: P) -> Result<Vec<(i64, P, P)>, Error> {
        let db = &self.db;
        validate(db, ts)?;
        let joined = joined_ends(db, ts)?;
        let mut axes: HashMap<i64, (P, P)> = HashMap::new();
        let mut order = vec![];
        let moved = ts.iter().filter_map(|t| if let Target::Wall(i) = t { Some(*i) } else { None });
        for w in moved.chain(joined.iter().map(|j| j.wall)) {
            if axes.contains_key(&w) {
                continue;
            }
            let r = wall_row(db, w)?;
            let mv = ts.contains(&Target::Wall(w));
            axes.insert(w, if mv { (add(r.a, v), add(r.b, v)) } else { (r.a, r.b) });
            order.push(w);
        }
        follow_ends(&mut axes, &joined, v)?;
        Ok(order.into_iter().map(|w| (w, axes[&w].0, axes[&w].1)).collect())
    }

    /// Vertical shift by `dz` metres of every kind that stores a height: one operation, one undo
    /// step. A kind without a height is refused and nothing changes.
    pub fn lift_elements(&mut self, ts: &[Target], dz: f64) -> Result<(), Error> {
        if !dz.is_finite() {
            return Err(Error::Invalid("lift: offset is not finite".into()));
        }
        // bodies keep their own operation; level-hosted kinds need the derived tables redone
        let body = |t: &Target| matches!(t, Target::Solid(_) | Target::Mass(_) | Target::Topo(_));
        let kind = if ts.iter().all(body) { "elem_lift" } else { "wall_lift" };
        // a lifted device or run takes the pipes and ducts joined to it along
        self.mep_follow(kind, ts, false, |m| m.lift_plain(kind, ts, dz))
    }

    fn lift_plain(&mut self, kind: &str, ts: &[Target], dz: f64) -> Result<(), Error> {
        self.modify(kind, |db, s| {
            validate(db, ts)?;
            if kind == "wall_lift" {
                crate::groups::whole_instances(db, ts, false)?;
            }
            let mut shifted = vec![];
            for &t in &ordered(ts) {
                save(db, s, t)?;
                match t {
                    Target::Solid(id) => crate::solids::lift(db, id, dz)?,
                    Target::Mass(id) => {
                        s.push(crate::mass::shift_in(db, id, (0.0, 0.0, dz))?);
                        shifted.push(id);
                    }
                    Target::Topo(id) => crate::topo::lift_in(db, id, dz)?,
                    _ => z::raise_held(db, t, ts, dz)?,
                }
            }
            if !shifted.is_empty() {
                s.push(crate::mass::follow_shifted(db, &shifted)?);
            }
            Ok(())
        })
    }

    /// Splits a slab by the line through `a` and `b` into two slabs of its type, offset,
    /// slope and parameters; each opening goes with the side it lies on. One undo step.
    /// Returns the new slab (the part left of a→b); the slab itself keeps the right part.
    pub fn split_slab(&mut self, slab: i64, a: P, b: P) -> Result<i64, Error> {
        self.modify("slab_split", |db, s| {
            let t = Target::Slab(slab);
            validate(db, &[t])?;
            let rings = slab_rings(db, slab)?;
            let (left, right) = split_rings(&rings, a, b)?;
            let shaped: i64 = db
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='slab_shape'",
                    [],
                    |r| r.get(0),
                )
                .and_then(|n: i64| {
                    if n == 0 {
                        Ok(0)
                    } else {
                        db.query_row("SELECT count(*) FROM slab_shape WHERE slab=?1", [slab], |r| r.get(0))
                    }
                })?;
            if shaped > 0 {
                return Err(Error::Invalid(format!("slab {slab}: a shaped slab is split in its sketch")));
            }
            let new = apply(db, s, &[t], Xf::translate((0.0, 0.0)), true)?;
            let Some(&Target::Slab(n)) = new.first() else {
                return Err(Error::Invalid(format!("slab {slab}: the copy failed")));
            };
            // the part keeps the slab's own values and imported properties
            if db.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='pparam_val'", [], |r| r.get::<_, i64>(0))? > 0 {
                s.watermark(db, "pparam_val")?;
                db.execute(
                    "INSERT INTO pparam_val(param,kind,ref,value) SELECT param,kind,?2,value FROM pparam_val WHERE kind='slab' AND ref=?1",
                    params![slab, n],
                )?;
            }
            db.execute(
                "INSERT INTO prop(kind,ref,key,value,unit) SELECT kind,?2,key,value,unit FROM prop WHERE kind='slab' AND ref=?1",
                params![slab, n],
            )?;
            save(db, s, t)?;
            write_rings(db, slab, &right)?;
            write_rings(db, n, &left)?;
            Ok(n)
        })
    }

    /// Copies with offsets `vs` (several copies in one operation).
    pub fn copy_elements(&mut self, ts: &[Target], vs: &[P]) -> Result<Vec<Target>, Error> {
        self.modify("wall_copy", |db, s| {
            validate(db, ts)?;
            if vs.is_empty() {
                return me(ModifyError::Empty);
            }
            let mut out = vec![];
            for v in vs {
                out.extend(apply(db, s, ts, Xf::translate(*v), true)?);
            }
            Ok(out)
        })
    }

    /// Rotation about `c` by `angle` radians counter-clockwise; with `copy` a copy is rotated.
    pub fn rotate_elements(
        &mut self,
        ts: &[Target],
        c: P,
        angle: f64,
        copy: bool,
    ) -> Result<Vec<Target>, Error> {
        self.mep_follow("wall_rotate", ts, copy, |m| {
            m.modify("wall_rotate", |db, s| {
                validate(db, ts)?;
                let held = crate::groups::whole_instances(db, ts, copy)?;
                let xf = Xf::rotate(c, angle);
                let out = apply(db, s, ts, xf, copy)?;
                crate::groups::note_turn(db, s, &held, &xf)?;
                Ok(out)
            })
        })
    }

    /// Mirror about line a→b; hinges and opening sides are reflected geometrically.
    pub fn mirror_elements(
        &mut self,
        ts: &[Target],
        a: P,
        b: P,
        copy: bool,
    ) -> Result<Vec<Target>, Error> {
        self.mep_follow("wall_mirror", ts, copy, |m| {
            m.modify("wall_mirror", |db, s| {
                validate(db, ts)?;
                let held = crate::groups::whole_instances(db, ts, copy)?;
                let xf = Xf::mirror(a, b).ok_or(Error::Modify(ModifyError::Parallel))?;
                let out = apply(db, s, ts, xf, copy)?;
                crate::groups::note_turn(db, s, &held, &xf)?;
                Ok(out)
            })
        })
    }

    /// Uniform scale by `k` about `c` (`copy`: the scaled copies are added and returned). Plan
    /// geometry scales: wall ends, rings, grids, lines, arc radii and hosted offsets along the
    /// host; thicknesses, type sizes, heights and point-element sizes stay. Refused with a
    /// reason and nothing changed: `k <= 0`, group members (unless copied), pinned elements and
    /// kinds without a plan scale.
    pub fn scale_elements(
        &mut self,
        ts: &[Target],
        c: P,
        k: f64,
        copy: bool,
    ) -> Result<Vec<Target>, Error> {
        if !(k.is_finite() && k > 0.0) {
            return Err(Error::Invalid(format!(
                "scale factor must be greater than zero, got {k}"
            )));
        }
        if !(c.0.is_finite() && c.1.is_finite()) {
            return Err(Error::Invalid("scale: base point is not finite".into()));
        }
        self.mep_follow("elem_scale", ts, copy, |m| {
            m.modify("elem_scale", |db, s| {
                validate(db, ts)?;
                reject_group_scale(db, ts, copy)?;
                for &t in ts {
                    scalable(db, t, ts)?;
                }
                apply(db, s, ts, Xf::scale(c, k), copy)
            })
        })
    }

    /// The targets of `ts` a plan scale does not take (a body, a mass, a terrain, a hosted part
    /// without its host): the whole scale is refused while there is one.
    pub fn unscalable(&self, ts: &[Target]) -> Vec<Target> {
        ts.iter().copied().filter(|&t| scalable(&self.db, t, ts).is_err()).collect()
    }

    /// Linear array: `count` instances including the original, no group.
    pub fn array_linear(
        &mut self,
        ts: &[Target],
        count: usize,
        spacing: Spacing,
    ) -> Result<Vec<Target>, Error> {
        self.modify("wall_array", |db, s| {
            validate(db, ts)?;
            if count < 2 {
                return me(ModifyError::BadCount);
            }
            let step = match spacing {
                Spacing::Step(v) => v,
                Spacing::Fit(v) => scale(v, 1.0 / (count - 1) as f64),
            };
            let mut out = vec![];
            for k in 1..count {
                out.extend(apply(
                    db,
                    s,
                    ts,
                    Xf::translate(scale(step, k as f64)),
                    true,
                )?);
            }
            Ok(out)
        })
    }

    /// Radial array about `c`: `count` instances over the angle `total` (2π is a full circle).
    pub fn array_radial(
        &mut self,
        ts: &[Target],
        count: usize,
        c: P,
        total: f64,
    ) -> Result<Vec<Target>, Error> {
        self.modify("wall_array_radial", |db, s| {
            validate(db, ts)?;
            if count < 2 {
                return me(ModifyError::BadCount);
            }
            let full = (total.abs() - std::f64::consts::TAU).abs() < 1e-9;
            let step = total / if full { count } else { count - 1 } as f64;
            let mut out = vec![];
            for k in 1..count {
                out.extend(apply(db, s, ts, Xf::rotate(c, step * k as f64), true)?);
            }
            Ok(out)
        })
    }

    /// Parallel copy of a wall at `dist` to the left (`left`) or right of the axis; an arc is offset concentrically.
    pub fn offset_wall(&mut self, id: i64, dist: f64, left_side: bool) -> Result<i64, Error> {
        self.modify("wall_offset", |db, s| {
            // an offset copy of one arc of the chain would not follow the spline axis
            crate::wall_spline::refuse_piece(db, id)?;
            let w = wall_row(db, id)?;
            let t = Target::Wall(id);
            if !(dist > 0.0 && dist.is_finite()) {
                return me(ModifyError::Degenerate(t));
            }
            let d = if left_side { dist } else { -dist };
            let n = dup_rows(db, "wall", "id", id, &[])?[0].1;
            let (a, b) = if w.bulge == 0.0 {
                let o = scale(left(unit(sub(w.b, w.a))), d);
                (add(w.a, o), add(w.b, o))
            } else {
                let arc = arc_of(&w, t)?;
                let c = (arc.center.x, arc.center.y);
                // the left side of a counter-clockwise arc faces the centre
                let r = arc.radius - if w.bulge > 0.0 { d } else { -d };
                if r < Tol::default().length {
                    return me(ModifyError::Degenerate(t));
                }
                let k = r / arc.radius;
                (add(c, scale(sub(w.a, c), k)), add(c, scale(sub(w.b, c), k)))
            };
            db.execute(
                "UPDATE wall SET ax=?2,ay=?3,bx=?4,by=?5 WHERE id=?1",
                params![n, a.0, a.1, b.0, b.1],
            )?;
            s.watermark(db, "load")?;
            crate::floor_loads::copy(db, &[("wall", id, n)])?;
            Ok(n)
        })
    }

    /// Offsets the edges of a slab's outer outline by `dist` outward (< 0 inward).
    pub fn offset_slab(&mut self, id: i64, dist: f64) -> Result<(), Error> {
        self.modify("slab_offset", |db, s| {
            let t = Target::Slab(id);
            validate(db, &[t])?;
            save(db, s, t)?;
            let rings = slab_rings(db, id)?;
            let mut out = vec![];
            for (ring, pts) in rings {
                if ring != 0 {
                    out.push((ring, pts));
                    continue;
                }
                let n = pts.len();
                let mut q = vec![];
                for i in 0..n {
                    let (p0, p1, p2) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
                    let (u0, u1) = (unit(sub(p1, p0)), unit(sub(p2, p1)));
                    // counter-clockwise outline: outward is the right normal
                    let (o0, o1) = (scale(left(u0), -dist), scale(left(u1), -dist));
                    let p = intersect(add(p0, o0), u0, add(p1, o1), u1).unwrap_or(add(p1, o1));
                    q.push(p);
                }
                if area(&q) <= Tol::default().length || !simple(&q) || area(&q) * area(&pts) < 0.0 {
                    return me(ModifyError::Degenerate(t));
                }
                out.push((0, q));
            }
            write_rings(db, id, &out)
        })
    }

    /// Trim/extend two straight walls to a corner: the ends nearest the intersection meet there.
    pub fn trim_corner(&mut self, w1: i64, w2: i64) -> Result<(), Error> {
        self.trim_corner_at(w1, w2, None, None)
    }

    /// Like `trim_corner`; with a click point per wall and a corner inside that wall, the
    /// clicked part is kept. A corner outside the wall extends its nearest end; a click
    /// exactly on the corner is refused.
    pub fn trim_corner_at(
        &mut self,
        w1: i64,
        w2: i64,
        click1: Option<P>,
        click2: Option<P>,
    ) -> Result<(), Error> {
        self.modify("wall_trim_corner", |db, s| {
            let (a, b) = (straight(db, w1, "trim")?, straight(db, w2, "trim")?);
            if w1 == w2 {
                return me(ModifyError::Parallel);
            }
            let p = intersect(a.a, sub(a.b, a.a), b.a, sub(b.b, b.a))
                .ok_or(Error::Modify(ModifyError::Parallel))?;
            let mut ends = vec![];
            for (id, w, click) in [(w1, a, click1), (w2, b, click2)] {
                let end_b = match click {
                    Some(c) => {
                        let (u, l) = (unit(sub(w.b, w.a)), len(sub(w.b, w.a)));
                        let (tp, tc) = (dot(sub(p, w.a), u), dot(sub(c, w.a), u));
                        let eps = Tol::default().length;
                        if tp > eps && tp < l - eps {
                            if (tc - tp).abs() < eps {
                                return me(ModifyError::OnBoundary);
                            }
                            tc < tp
                        } else {
                            near_end(&w, p)
                        }
                    }
                    None => near_end(&w, p),
                };
                ends.push((id, end_b));
            }
            for (id, end_b) in ends {
                save(db, s, Target::Wall(id))?;
                set_end(db, id, end_b, p)?;
            }
            Ok(())
        })
    }

    /// Trim/extend a straight wall to the reference line (nearest end).
    pub fn trim_to(&mut self, wall: i64, r: Reference) -> Result<(), Error> {
        self.trim_to_at(wall, r, None)
    }

    /// Like `trim_to`; with a click point and a boundary crossing the wall, the clicked part
    /// is kept and the other end moves to the boundary. A boundary outside the wall extends
    /// the nearest end; a click exactly on the boundary is refused.
    pub fn trim_to_at(&mut self, wall: i64, r: Reference, click: Option<P>) -> Result<(), Error> {
        self.modify("wall_trim", |db, s| {
            let w = straight(db, wall, "trim")?;
            let (q, d) = match r {
                Reference::Wall(o) => {
                    if o == wall {
                        return me(ModifyError::Parallel);
                    }
                    let x = straight(db, o, "trim reference")?;
                    (x.a, sub(x.b, x.a))
                }
                Reference::Line(a, b) => (a, sub(b, a)),
            };
            if len(d) < EPS {
                return me(ModifyError::Parallel);
            }
            let p =
                intersect(w.a, sub(w.b, w.a), q, d).ok_or(Error::Modify(ModifyError::Parallel))?;
            let end_b = match click {
                Some(c) => {
                    let (u, l) = (unit(sub(w.b, w.a)), len(sub(w.b, w.a)));
                    let (tp, tc) = (dot(sub(p, w.a), u), dot(sub(c, w.a), u));
                    let eps = Tol::default().length;
                    if tp > eps && tp < l - eps {
                        if (tc - tp).abs() < eps {
                            return me(ModifyError::OnBoundary);
                        }
                        tc < tp
                    } else {
                        near_end(&w, p)
                    }
                }
                None => near_end(&w, p),
            };
            save(db, s, Target::Wall(wall))?;
            set_end(db, wall, end_b, p)
        })
    }

    /// Splits a wall at point `p` (projected onto the axis): openings stay on their parts,
    /// dimensions to end b move to the new part. Returns the id of the right part.
    pub fn split_wall_at(&mut self, wall: i64, p: P) -> Result<i64, Error> {
        self.modify("wall_split_at", |db, s| {
            let w = wall_row(db, wall)?;
            let tg = Target::Wall(wall);
            let (t, l) = if w.bulge == 0.0 {
                let d = sub(w.b, w.a);
                (dot(sub(p, w.a), unit(d)), len(d))
            } else {
                let arc = arc_of(&w, tg)?;
                (arc.param_of(v2(p.0, p.1)), arc.length())
            };
            let eps = Tol::default().length;
            if !(t > eps && t < l - eps) {
                return me(ModifyError::OffWall(wall));
            }
            split_t_in(db, s, wall, t)
        })
    }

    /// Splits a wall into `n` parts of equal axis length in one journal entry (one undo).
    /// Returns the ids of all parts in order from end a; the first part keeps the wall id.
    pub fn divide_wall(&mut self, wall: i64, n: usize) -> Result<Vec<i64>, Error> {
        if !(2..=MAX_DIVIDE).contains(&n) {
            return Err(Error::Invalid(format!("divide: parts {n} outside 2..={MAX_DIVIDE}")));
        }
        self.modify("wall_divide", |db, s| {
            let w = wall_row(db, wall)?;
            let l = if w.bulge == 0.0 {
                len(sub(w.b, w.a))
            } else {
                arc_of(&w, Target::Wall(wall))?.length()
            };
            let step = l / n as f64;
            if step <= Tol::default().length {
                return me(ModifyError::OffWall(wall));
            }
            let mut out = vec![wall];
            let mut cur = wall;
            for _ in 1..n {
                cur = split_t_in(db, s, cur, step)?;
                out.push(cur);
            }
            Ok(out)
        })
    }
}

/// Upper bound for [`Model::divide_wall`]: keeps one call from flooding the model.
pub const MAX_DIVIDE: usize = 100;

/// Splits a wall at distance `t` along the axis inside an open edit: wall snapshot, split,
/// dimensions to end b move to the new part. Returns the id of the new (right) part.
fn split_t_in(db: &Connection, s: &mut Snapshots, wall: i64, t: f64) -> Result<i64, Error> {
    save(db, s, Target::Wall(wall))?;
    let dims: Vec<(i64, String)> = {
        let mut st = db.prepare("SELECT id,refs FROM dim WHERE kind<>'tag'")?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        v
    };
    s.watermark(db, "load")?;
    for id in crate::floor_loads::loads_on(db, "wall", wall)? {
        s.save(db, "load", "id", id)?;
    }
    let (new, _) = split_in(db, wall, t)?;
    for (d, refs) in dims {
        let mut rs = parse_refs(&refs)?;
        let mut hit = false;
        for r in &mut rs {
            match r {
                DimRef::WallEnd {
                    wall: x, end: 1, ..
                }
                | DimRef::AxisEnd { wall: x, end: 1 }
                    if *x == wall =>
                {
                    *x = new;
                    hit = true;
                }
                _ => {}
            }
        }
        if hit {
            s.save(db, "dim", "id", d)?;
            db.execute(
                "UPDATE dim SET refs=?2 WHERE id=?1",
                params![d, refs_text(&rs)],
            )?;
        }
    }
    Ok(new)
}

impl Model {

    /// Align: the edge/axis/face is placed on the reference line a→b (must be parallel),
    /// and the element moves along the normal together with its hosted openings.
    pub fn align(&mut self, e: AlignEdge, a: P, b: P) -> Result<(), Error> {
        self.modify("wall_align", |db, s| {
            let (target, p, u) = match e {
                AlignEdge::WallAxis(w) | AlignEdge::WallFace { wall: w, .. } => {
                    let r = straight(db, w, "align")?;
                    let u = unit(sub(r.b, r.a));
                    let off = match e {
                        AlignEdge::WallFace { face, .. } => {
                            let (total, off0) = wall_thickness(db, w)?;
                            if face == 0 {
                                off0
                            } else {
                                off0 - total
                            }
                        }
                        _ => 0.0,
                    };
                    (Target::Wall(w), add(r.a, scale(left(u), off)), u)
                }
                AlignEdge::SlabEdge { slab, idx } => {
                    let t = Target::Slab(slab);
                    validate(db, &[t])?;
                    let rings = slab_rings(db, slab)?;
                    let outer = rings
                        .iter()
                        .find(|r| r.0 == 0)
                        .map(|r| r.1.clone())
                        .unwrap_or_default();
                    if idx >= outer.len() {
                        return me(ModifyError::NotFound(t));
                    }
                    let (p0, p1) = (outer[idx], outer[(idx + 1) % outer.len()]);
                    (t, p0, unit(sub(p1, p0)))
                }
                AlignEdge::LineAxis(t, at) => {
                    validate(db, &[t])?;
                    let (p0, p1) = line_ops::align_piece(db, t, at)?;
                    (t, p0, unit(sub(p1, p0)))
                }
            };
            let d = sub(b, a);
            if len(d) < EPS {
                return me(ModifyError::Parallel);
            }
            let ud = unit(d);
            if cross(u, ud).abs() > 1e-9 {
                return me(ModifyError::NotParallel);
            }
            let n = left(ud);
            let v = scale(n, dot(sub(a, p), n));
            apply(db, s, &[target], Xf::translate(v), false).map(|_| ())
        })
    }
}

/// The rings of a slab on each side of the line a→b: (left, right). The line must cross the
/// outline once on each side and miss every opening.
fn split_rings(rings: &[(i64, Vec<P>)], a: P, b: P) -> Result<(Vec<(i64, Vec<P>)>, Vec<(i64, Vec<P>)>), Error> {
    let bad = |m: &str| Err(Error::Invalid(format!("split slab: {m}")));
    let d = sub(b, a);
    if !(len(d) > 1e-6) || !a.0.is_finite() || !a.1.is_finite() || !b.0.is_finite() || !b.1.is_finite() {
        return bad("the line needs two distinct points");
    }
    let n = unit(left(d));
    let side = |p: P| dot(sub(p, a), n);
    let Some((_, outer)) = rings.first() else { return bad("the slab has no outline") };
    let crossings = (0..outer.len())
        .filter(|&i| {
            let (p, q) = (side(outer[i]), side(outer[(i + 1) % outer.len()]));
            (p > 1e-9 && q <= 1e-9) || (p <= 1e-9 && q > 1e-9)
        })
        .count();
    if crossings == 0 {
        return bad("the line does not cross the slab");
    }
    if crossings > 2 {
        return bad("the line crosses the outline more than twice; split it in two steps");
    }
    let pts = |r: &[P]| r.iter().map(|p| v2(p.0, p.1)).collect::<Vec<_>>();
    let back = |r: Vec<ddc_geom::V2>| r.into_iter().map(|p| (p.x, p.y)).collect::<Vec<P>>();
    let nv = v2(n.0, n.1);
    let c = dot(a, n);
    let l = back(ddc_geom::poly::clip_half(&pts(outer), -nv, -c));
    let r = back(ddc_geom::poly::clip_half(&pts(outer), nv, c));
    let tiny = |r: &[P]| r.len() < 3 || ddc_geom::poly::area(&pts(r)).abs() < 1e-6;
    if tiny(&l) || tiny(&r) {
        return bad("the line does not cross the slab");
    }
    let (mut lo, mut ro) = (vec![(rings[0].0, l)], vec![(rings[0].0, r)]);
    for (k, hole) in &rings[1..] {
        let (min, max) = hole.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(side(*p)), hi.max(side(*p))));
        if min < -1e-6 && max > 1e-6 {
            return bad("the line runs through an opening; move it clear of the opening");
        }
        if min >= -1e-6 { &mut lo } else { &mut ro }.push((*k, hole.clone()));
    }
    let renumber = |v: Vec<(i64, Vec<P>)>| v.into_iter().enumerate().map(|(i, r)| (i as i64, r.1)).collect();
    Ok((renumber(lo), renumber(ro)))
}

fn slab_rings(db: &Connection, id: i64) -> Result<Vec<(i64, Vec<P>)>, Error> {
    let mut st = db.prepare("SELECT ring,x,y FROM slab_vertex WHERE slab=?1 ORDER BY ring, idx")?;
    let rows = st.query_map([id], |r| Ok((r.get::<_, i64>(0)?, (r.get(1)?, r.get(2)?))))?;
    let mut rings: Vec<(i64, Vec<P>)> = vec![];
    for r in rows {
        let (ring, p) = r?;
        if rings.last().map(|x| x.0) != Some(ring) {
            rings.push((ring, vec![]));
        }
        if let Some(l) = rings.last_mut() {
            l.1.push(p);
        }
    }
    Ok(rings)
}

fn area(p: &[P]) -> f64 {
    let n = p.len();
    (0..n).map(|i| cross(p[i], p[(i + 1) % n])).sum::<f64>() / 2.0
}

/// No intersections between non-adjacent edges.
fn simple(p: &[P]) -> bool {
    let n = p.len();
    let hit = |a: P, b: P, c: P, d: P| {
        let o = |p: P, q: P, r: P| cross(sub(q, p), sub(r, p));
        o(a, b, c) * o(a, b, d) < 0.0 && o(c, d, a) * o(c, d, b) < 0.0
    };
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            if hit(p[i], p[(i + 1) % n], p[j], p[(j + 1) % n]) {
                return false;
            }
        }
    }
    true
}

#[path = "line_ops.rs"]
mod line_ops;
#[path = "modify_pattern.rs"]
mod pattern;
#[path = "modify_z.rs"]
mod z;
pub use line_ops::{Line, LineAt, LINE_KINDS};
pub use pattern::{
    path_preview, surface_preview, GridDiv, PathCount, PatternFace, PatternPlacement,
    PatternPreview, SurfaceUp, MAX_PATTERN_COPIES,
};

#[cfg(test)]
#[path = "modify_tests.rs"]
mod tests;
