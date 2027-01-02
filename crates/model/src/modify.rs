// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Element modification: move, copy, rotate, mirror, arrays, offset, trim/extend, split, align.
//! Each call is one transaction and one undo step; on error the state is unchanged. Openings and
//! panels follow their host via `along`/indices, dimensions that reference elements stay
//! associative, and joints and rooms are recomputed by `regenerate`.

use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol};
use rusqlite::{params, types::Value, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};

use crate::annot::{parse_ref, refs_text};
use crate::ops::{Inv, Snapshots};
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
    /// Axis of a wall.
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
    #[error("opening {0} would overlap opening {1}")]
    OpeningOverlap(i64, i64),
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

/// Refuses distances and angles that lead to no place.
pub(crate) fn finite(v: &[f64]) -> Result<(), Error> {
    match v.iter().all(|x| x.is_finite()) {
        true => Ok(()),
        false => Err(Error::Invalid("the distance or angle is not a finite number".into())),
    }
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
    /// Refuses a transform that would carry elements to no place.
    fn checked(&self) -> Result<(), Error> {
        finite(&[self.m[0][0], self.m[0][1], self.m[1][0], self.m[1][1], self.t.0, self.t.1])
    }
    pub(crate) fn translate(v: P) -> Self {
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
const TABLES: [&str; 50] = [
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
    "sweep",
    "soffit",
    "roof_taper",
    "roof_drain",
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

impl Target {
    /// The table and the row of the element.
    pub fn row(self) -> (&'static str, i64) {
        table_of(self)
    }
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
    let all: HashSet<(&str, i64)> = ms.iter().map(|m| (m.0.as_str(), m.1)).collect();
    for (k, id) in ms {
        match target_in(k, *id) {
            Some(t) => ts.push(t),
            None if crate::groups::rides(db, &all, k, *id) || crate::group_parts::is_part(k) => {}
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
    apply_elements(db, s, &ts, *xf, false)?;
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

/// Copies what element `old` of `table` keeps beside its row (values, variant, bars) to `new`.
pub(crate) fn copy_beside(db: &Connection, s: &mut Snapshots, table: &str, old: i64, new: i64) -> Result<(), Error> {
    carry::copy(db, s, table, old, new)
}

/// Component that fills the opening.
pub(crate) fn fill_of(db: &Connection, opening: i64) -> Result<Option<i64>, Error> {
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
            if crate::wall_edit::has_table(db, "wall_sweep")? {
                s.save(db, "wall_sweep", "wall", i)?;
            }
        }
        Target::Opening(i) => {
            if let Some(c) = fill_of(db, i)? {
                s.save(db, "comp", "id", c)?;
            }
        }
        Target::Curtain(i) => s.save(db, "curtain_panel", "cw", i)?,
        Target::Slab(i) => {
            s.save(db, "slab_vertex", "slab", i)?;
            s.save(db, "roof_taper", "slab", i)?;
            let q = "SELECT id FROM roof_taper WHERE slab=?1";
            let tapers: Vec<i64> = db.prepare_cached(q)?.query_map([i], |r| r.get(0))?.collect::<Result<_, _>>()?;
            for t in tapers {
                s.save(db, "roof_drain", "taper", t)?;
            }
        }
        Target::Solid(i) => s.save(db, "solid_host", "solid", i)?,
        Target::Ceiling(i) => {
            s.save(db, "ceiling_vertex", "ceiling", i)?;
            s.save(db, "prop", "ref", i)?;
        }
        Target::Raft(i) => s.save(db, "raft_vertex", "raft", i)?,
        Target::BeamSystem(i) => s.save(db, "beam_system_vertex", "sys", i)?,
        Target::Railing(i) => s.save(db, "railing_vertex", "railing", i)?,
        Target::Roof(i) => {
            s.save(db, "roof_vertex", "roof", i)?;
            s.save(db, "comp", "host_roof", i)?;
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
    grids: HashMap<i64, i64>,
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

/// The targets of a move: a linked boolean result stands for the parts that drive it.
fn with_parts(db: &Connection, ts: &[Target]) -> Result<Vec<Target>, Error> {
    let mass = |t: &Target| if let Target::Mass(i) = t { Some(*i) } else { None };
    let ids: Vec<i64> = ts.iter().filter_map(mass).collect();
    if ids.is_empty() {
        return Ok(ts.to_vec());
    }
    let parts = crate::mass::bool_link::movable(db, &ids)?;
    Ok(ts.iter().copied().filter(|t| mass(t).is_none()).chain(parts.into_iter().map(Target::Mass)).collect())
}

/// What of `ts` can end a wall from above, as the roof rule names it.
fn roofs_of(ts: &[Target]) -> Vec<i64> {
    ts.iter()
        .filter_map(|t| match t {
            Target::Roof(r) => Some(*r),
            Target::Slab(s) => Some(crate::roof_auto::slab_roof(*s)),
            _ => None,
        })
        .collect()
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
    let mut seen = HashSet::new();
    let mut v: Vec<Target> = ts.iter().copied().filter(|t| seen.insert(*t)).collect();
    v.sort_by_key(rank);
    v
}

/// Pairs (opening of `ts`, another opening of its wall) that share a part of the wall face.
pub(crate) fn opening_overlaps(db: &Connection, ts: &[Target]) -> Result<Vec<(i64, i64)>, Error> {
    let mut out = vec![];
    for t in ts {
        let Target::Opening(id) = t else { continue };
        let mut st = db.prepare_cached(
            "SELECT o.id FROM opening m JOIN opening o ON o.wall=m.wall AND o.id<>m.id WHERE m.id=?1 \
             AND o.along < m.along+m.width-1e-6 AND m.along < o.along+o.width-1e-6 \
             AND o.sill < m.sill+m.height-1e-6 AND m.sill < o.sill+o.height-1e-6 ORDER BY o.id",
        )?;
        for o in st.query_map([id], |r| r.get(0))? {
            out.push((*id, o?));
        }
    }
    Ok(out)
}

/// Refuses openings of `ts` that now overlap another one and did not `before`.
pub(crate) fn openings_clear(db: &Connection, ts: &[Target], before: &[(i64, i64)]) -> Result<(), Error> {
    match opening_overlaps(db, ts)?.into_iter().find(|p| !before.contains(p)) {
        Some((a, b)) => me(ModifyError::OpeningOverlap(a, b)),
        None => Ok(()),
    }
}

/// How far opening `id` stands above the top of its wall, metres; zero or less under it.
pub(crate) fn head_above(db: &Connection, id: i64) -> Result<(i64, f64), Error> {
    let (wall, o) = db.query_row("SELECT wall,along,width,sill,height,kind FROM opening WHERE id=?1", [id], |r| {
        let (along, width, sill) = (r.get(1)?, r.get(2)?, r.get(3)?);
        Ok((r.get::<_, i64>(0)?, crate::OpeningSpec { along, width, sill, height: r.get(4)?, kind: r.get(5)? }))
    })?;
    Ok((wall, crate::opening_gaps::above_top(db, wall, &o)?))
}

/// Openings that took a new place in their wall, with how far each stood above its top before: a
/// roof that cut the wall makes way for them, any other top refuses what now stands further above.
fn tops_clear(db: &Connection, s: &mut Snapshots, ids: &[(i64, f64)]) -> Result<(), Error> {
    s.push_first(crate::roof_auto::sync_openings(db, Default::default(), ids.iter().map(|o| o.0), None)?);
    for (id, was) in ids {
        let (wall, over) = head_above(db, *id)?;
        if over > was.max(0.0) + 1e-6 {
            return Err(Error::OpeningOutsideHost { kind: "wall", host: wall });
        }
    }
    Ok(())
}

/// The copies `out`, once all of them are in place: their openings lie on no other one and under
/// the top of the wall. Openings copied with their wall are not in `out`.
pub(crate) fn copies_clear(db: &Connection, s: &mut Snapshots, out: &[Target]) -> Result<(), Error> {
    openings_clear(db, out, &[])?;
    let ids: Vec<(i64, f64)> =
        out.iter().filter_map(|t| if let Target::Opening(o) = t { Some((*o, 0.0)) } else { None }).collect();
    tops_clear(db, s, &ids)
}

/// `ts` with the railings that follow one of its stairs, ramps or floors.
fn with_railings(db: &Connection, ts: &[Target]) -> Result<Vec<Target>, Error> {
    let mut seen: HashSet<Target> = ts.iter().copied().collect();
    let mut all = ts.to_vec();
    for t in ts {
        let (table, id) = table_of(*t);
        if crate::edge_host::host_kind(table).is_none() {
            continue;
        }
        for r in crate::edge_host::hosted_on(db, table, id)? {
            if seen.insert(Target::Railing(r)) {
                all.push(Target::Railing(r));
            }
        }
    }
    Ok(all)
}

/// Applies `xf` to the elements (or to their copies when `copy`); new elements follow the order of
/// `ts`. A copied stair, ramp or floor brings its railings, which the answer does not name. What is drawn over a storey follows when the whole storey moves.
pub(crate) fn apply(
    db: &Connection,
    s: &mut Snapshots,
    ts: &[Target],
    xf: Xf,
    copy: bool,
) -> Result<Vec<Target>, Error> {
    xf.checked()?;
    let along = copy && !xf.scales();
    let (mut out, pairs) = if along {
        apply_elements(db, s, &with_railings(db, ts)?, xf, copy)?
    } else {
        apply_elements(db, s, ts, xf, copy)?
    };
    if along {
        let own: HashSet<Target> = ts.iter().copied().collect();
        let brought: HashSet<i64> =
            pairs.iter().filter(|p| p.0 == "railing" && !own.contains(&Target::Railing(p.1))).map(|p| p.2).collect();
        out.retain(|t| !matches!(t, Target::Railing(n) if brought.contains(n)));
    }
    if copy {
        crate::groups::copied(db, s, &pairs, &xf)?;
    } else {
        follow_whole(db, s, ts, &xf)?;
        if xf.m == [[1.0, 0.0], [0.0, 1.0]] {
            crate::groups::note_move(db, s, ts, xf.t)?;
        }
    }
    Ok(out)
}

/// What is drawn over a storey and is no element of its own, once the elements `ts` have moved.
pub(crate) fn follow_whole(db: &Connection, s: &mut Snapshots, ts: &[Target], xf: &Xf) -> Result<(), Error> {
    crate::area_scheme::follow(db, s, ts, |p| xf.p(p), xf.mirrored())?;
    crate::dependent::follow(db, s, ts, |p| xf.p(p))
}

/// [`apply`] to the elements alone: a group instance being placed or edited is no moved storey.
fn apply_elements(
    db: &Connection,
    s: &mut Snapshots,
    ts: &[Target],
    xf: Xf,
    copy: bool,
) -> Result<(Vec<Target>, Vec<(&'static str, i64, i64)>), Error> {
    let ts = if copy { ordered(ts) } else { ordered(&with_parts(db, ts)?) };
    // copies are checked by the caller, once all are in place
    let overlaps = if copy { vec![] } else { opening_overlaps(db, &ts)? };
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
    let mut hosted_comps = vec![];
    if copy {
        crate::datum_xf::watermarks(db, s, &ts)?;
    }
    let fol = if copy {
        vec![]
    } else {
        crate::datum_xf::followers(db, &ts)?
    };
    let (mut left, mut heads) = (vec![], vec![]);
    // a strip's outline is joined with its neighbours: its frame is read while none of them has moved
    let mut strip_bars = std::collections::HashMap::new();
    for t in &ts {
        if let (true, Target::StripFooting(i)) = (copy, *t) {
            strip_bars.insert(i, carry::bar_bases(db, "strip_footing", i)?);
        }
    }
    let mut strips = vec![];
    if !copy {
        let carried = ts.iter().filter_map(|t| if let Target::StripFooting(i) = *t { Some(i) } else { None }).collect();
        let images = [xf.p((0.0, 0.0)), xf.p((1.0, 0.0)), xf.p((0.0, 1.0))];
        crate::rebar::note_moved(Some(crate::rebar::Moved { strips: carried, walls: walls.clone(), images }));
    }
    for (k, &t) in ts.iter().enumerate() {
        if copy {
            crate::tick::step("copy", k, ts.len())?;
        }
        let (table, id0) = table_of(t);
        if matches!(t, Target::Room(r) if zoned.contains(&r)) {
            continue;
        }
        if let Target::Opening(o) = t {
            if walls.contains(&host_of(db, o)?) {
                continue; // goes along with its host
            }
            if !copy {
                left.extend(crate::roof_auto::opening_leaves(db, o)?);
                heads.push((o, head_above(db, o)?.1));
            }
        }
        if let Target::Component(c) = t {
            let h: Option<i64> =
                db.query_row("SELECT host_wall FROM comp WHERE id=?1", [c], |r| r.get(0))?;
            if h.is_some_and(|h| walls.contains(&h)) {
                continue;
            }
            // a roof carries what stands on it
            let r: Option<i64> = db.query_row("SELECT host_roof FROM comp WHERE id=?1", [c], |r| r.get(0))?;
            if r.is_some_and(|r| ts.contains(&Target::Roof(r))) {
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
                Target::RefPlane(_) | Target::View(_) => {
                    let sql = format!("SELECT name FROM {table} WHERE id=?1");
                    let name: String = db.query_row(&sql, [id0], |r| r.get(0))?;
                    let name = crate::datum::next_free(db, table, &name)?;
                    let n = dup_rows(db, table, "id", id0, &[])?[0].1;
                    db.execute(&format!("UPDATE {table} SET name=?2 WHERE id=?1"), params![n, name])?;
                    n
                }
                _ => dup_rows(db, table, "id", id0, &[])?[0].1,
            };
            if crate::edge_host::host_kind(table).is_some() {
                map.hosts.insert((table, id0), n);
            }
            carry::copy(db, s, table, id0, n)?;
            match t {
                Target::Railing(_) => {
                    dup_rows(db, "railing_vertex", "railing", id0, &[("railing", n)])?;
                }
                Target::Wall(_) => {
                    map.walls.insert(id0, n);
                    for (o, no) in dup_rows(db, "opening", "wall", id0, &[("wall", n)])? {
                        map.openings.insert(o, no);
                        carry::copy(db, s, "opening", o, no)?;
                    }
                    for (o, no) in dup_rows(db, "comp", "host_wall", id0, &[("host_wall", n)])? {
                        carry::copy(db, s, "comp", o, no)?;
                        hosted_comps.push(("comp", o, no));
                    }
                    // older files may still hold a profile of a wall that went on this id
                    s.save_over(db, "wall_profile", "wall", n)?;
                    db.execute("DELETE FROM wall_profile WHERE wall=?1", [n])?;
                    dup_rows(db, "wall_profile", "wall", id0, &[("wall", n)])?;
                }
                Target::Opening(_) => {
                    map.openings.insert(id0, n);
                    // linked to the new opening by place when the operation ends
                    if let Some(c) = fill_of(db, id0)? {
                        let nc = dup_rows(db, "comp", "id", c, &[])?[0].1;
                        carry::copy(db, s, "comp", c, nc)?;
                        map.fills.insert(n, nc);
                        hosted_comps.push(("comp", c, nc));
                    }
                }
                Target::Column(_) => {
                    map.cols.insert(id0, n);
                }
                Target::Beam(_) => {
                    map.beams.insert(id0, n);
                }
                Target::Grid(_) => {
                    map.grids.insert(id0, n);
                }
                Target::Curtain(_) => {
                    dup_rows(db, "curtain_panel", "cw", id0, &[("cw", n)])?;
                }
                Target::Slab(_) => {
                    dup_rows(db, "slab_vertex", "slab", id0, &[("slab", n)])?;
                    carry::edges(db, "slab", id0, n)?;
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
                    carry::edges(db, "roof", id0, n)?;
                    for (c, nc) in dup_rows(db, "comp", "host_roof", id0, &[("host_roof", n)])? {
                        carry::copy(db, s, "comp", c, nc)?;
                        hosted_comps.push(("comp", c, nc));
                    }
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
                        carry::copy(db, s, "room", r, nr)?;
                        crate::rooms::renumber_copy(db, nr)?;
                        hosted_comps.push(("room", r, nr));
                        db.execute(
                            "INSERT INTO zone_room(room,zone) VALUES (?1,?2)",
                            params![nr, n],
                        )?;
                    }
                }
                _ => {}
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
            carry::save(db, s, table, id0)?;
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
        if let Target::Mass(m) = nt {
            // the form history knows a shift only; hosted elements follow it in this batch
            if xf.m != [[1.0, 0.0], [0.0, 1.0]] {
                return me(ModifyError::Unsupported("turning or mirroring a mass", nt));
            }
            s.push(crate::mass::shift_in(db, m, (xf.t.0, xf.t.1, 0.0))?);
            shifted.push(m);
        } else {
            let (kind, moved) = table_of(nt);
            let strip = matches!(nt, Target::StripFooting(_));
            let bars = if strip { vec![] } else { carry::bar_bases(db, kind, moved)? };
            transform(db, nt, xf, &map)?;
            carry::turn(db, &xf, kind, moved)?;
            if strip {
                strips.push((id0, moved));
            } else {
                carry::turn_bars(db, s, &xf, moved, bars, !copy)?;
            }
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
        carry::relink(db, &loaded)?;
        s.watermark(db, "load")?;
        crate::floor_loads::copy(db, &loaded)?;
        crate::mass::bool_link::copied(db, s, &loaded)?;
        crate::stair_well::follow::copied(db, &loaded)?;
    }
    for (old, new) in strips {
        let bars = strip_bars.remove(&old).unwrap_or_default();
        carry::turn_bars(db, s, &xf, new, bars, !copy)?;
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
    let ws = pick(|t| if let Target::Wall(w) = t { Some(*w) } else { None });
    let rs = roofs_of(moved);
    crate::roof_auto::retrim_after_xf(db, s, &ws, &rs, if copy { &ws } else { &[] })?;
    if xf.mirrored() {
        for (dim, refs) in crate::wall_frame::turned_dims(db, &ws.iter().copied().collect())? {
            s.save(db, "dim", "id", dim)?;
            db.execute("UPDATE dim SET refs=?2 WHERE id=?1", params![dim, refs])?;
        }
    }
    if !copy {
        openings_clear(db, &ts, &overlaps)?;
    }
    s.push_first(crate::roof_auto::sync_openings(db, Default::default(), None, left)?);
    tops_clear(db, s, &heads)?;
    if copy {
        carry::wall_edges(db, &map.walls)?;
        loaded.extend(hosted_comps);
        crate::gap_rule::copied(db, s, &loaded)?;
        // openings carried by a copied wall are members too
        loaded.extend(map.openings.iter().map(|(o, n)| ("opening", *o, *n)));
        carry::ports(db, s, &loaded)?;
    }
    Ok((out, loaded))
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
            crate::opening_reveal::mirror_laps(db, "wall=?1", id)?;
        }
        Target::Opening(id) => {
            let (wall, along, width): (i64, f64, f64) = db.query_row(
                "SELECT wall,along,width FROM opening WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let w = wall_row(db, wall)?;
            if w.bulge != 0.0 {
                if xf.m != [[1.0, 0.0], [0.0, 1.0]] {
                    return me(ModifyError::Unsupported("rotate/mirror/scale without its arc wall", t));
                }
                let Some((ax, o0, o1)) = crate::walls::arc_and_faces(db, wall)? else {
                    return me(ModifyError::Degenerate(Target::Wall(wall)));
                };
                // the place on the arc nearest to where the middle was dragged
                let to = ax.point_at(along + width / 2.0) + v2(xf.t.0, xf.t.1);
                if (to - ax.center).len() < 1e-6 {
                    return me(ModifyError::OpeningOutside(id));
                }
                let (x, m) = (ax.param_of(to), ax.opening_margin(width, o0, o1));
                let na = x - width / 2.0;
                if na < m - EPS || na + width > ax.length() - m + EPS {
                    return me(ModifyError::OpeningOutside(id));
                }
                db.execute("UPDATE opening SET along=?2 WHERE id=?1", params![id, na])?;
                let fill = match map.fills.get(&id) {
                    Some(c) => Some(*c),
                    None => fill_of(db, id)?,
                };
                if let Some(c) = fill {
                    db.execute("UPDATE comp SET x=?2 WHERE id=?1", params![c, x])?;
                }
                return Ok(());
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
            if flip_hinge {
                crate::opening_reveal::mirror_laps(db, "id=?1", id)?;
            }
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
                crate::curtain::keep_swings(db, id)?;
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
            crate::roof_edge::taper_transform(db, id, &|q| xf.p(q), &|q| xf.dir(q))?;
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
            let on: Vec<i64> = db
                .prepare_cached("SELECT id FROM comp WHERE host_roof=?1 ORDER BY id")?
                .query_map([id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for c in on {
                transform(db, Target::Component(c), xf, map)?;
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
                    let Ok(ax) = ArcAxis::new(v2(wr.a.0, wr.a.1), v2(wr.b.0, wr.b.1), wr.bulge, Tol::default()) else {
                        return me(ModifyError::Degenerate(Target::Wall(w)));
                    };
                    let side = |s: f64| {
                        let u = ax.tangent_at(s);
                        v2(-u.y, u.x)
                    };
                    let to = ax.point_at(x) + side(x) * y + v2(xf.t.0, xf.t.1);
                    // at the centre no place on the arc is nearest
                    if (to - ax.center).len() < 1e-6 {
                        return me(ModifyError::OffWall(w));
                    }
                    let nx = ax.param_of(to);
                    if nx < -EPS || nx > ax.length() + EPS {
                        return me(ModifyError::OffWall(w));
                    }
                    let ny = (to - ax.point_at(nx)).dot(side(nx));
                    db.execute("UPDATE comp SET x=?2, y=?3 WHERE id=?1", params![id, nx, ny])?;
                    return Ok(());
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
            crate::ceiling_grid::transform(db, id, |p| xf.p(p), |v| xf.dir(v))?;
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

pub(crate) fn parse_refs(s: &str) -> Result<Vec<DimRef>, Error> {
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
        | DimRef::WallLevel { wall, .. } => w(wall),
        DimRef::GridAt { grid, wall, .. } => {
            w(wall);
            if let Some(n) = map.grids.get(grid) {
                *grid = *n;
            }
        }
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
    // the left face; offset0 is the right one
    Ok((total, crate::walls::wall_offset0_or_centred(off0, total) + total))
}

/// Keeps what stands on the axis of a wall in place when its start goes `shift` along it and its
/// length from `was` to `nl`.
fn shift_hosted(db: &Connection, id: i64, shift: f64, was: f64, nl: f64) -> Result<(), Error> {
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
    crate::wall_frame::stretch(db, id, shift, was, nl)?;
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
    Ok(())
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
    shift_hosted(db, id, shift, len(sub(w.b, w.a)), nl)?;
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

/// Other levels whose room cut the wall crosses: its partitions there stand on it too.
fn storeys(db: &Connection, levels: &[(i64, f64)], wall: i64) -> Result<Vec<i64>, Error> {
    let (own, base, height): (i64, f64, f64) =
        db.query_row("SELECT level,base_offset,height FROM wall WHERE id=?1", [wall], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let Some(low) = levels.iter().find(|l| l.0 == own).map(|l| l.1 + base) else {
        return Ok(vec![]);
    };
    let cut = |l: &(i64, f64)| l.1 + crate::walls::ROOM_CUT;
    Ok(levels.iter().filter(|l| l.0 != own && low < cut(l) && low + height > cut(l)).map(|l| l.0).collect())
}

/// Whether a wall of `rows` runs along the axis `a`-`b` through `p`: an end there stands on it,
/// not on the wall from another level.
fn own_wall_at(rows: &[Row], a: P, b: P, p: P) -> bool {
    let u = unit(sub(b, a));
    rows.iter().any(|o| {
        o.3.abs() < 1e-9
            && len(sub(o.2, o.1)) > 1e-9
            && cross(unit(sub(o.2, o.1)), u).abs() < 1e-6
            && seg_dist(p, o.1, o.2) <= JOIN_TOL
    })
}

/// Ends of unmoved straight walls on a moved straight wall: they follow it, as in the joins of
/// the plan, on every storey the moved wall stands through. A pinned wall and an end whose join is not allowed stay where they are.
fn joined_ends(db: &Connection, ts: &[Target]) -> Result<Vec<JoinedEnd>, Error> {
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
    // a form in `ts` puts its walls on its faces itself: dragged as well they would move twice
    let hosted = crate::whole_level::carried(db, ts)?;
    // read once per move: a query for every pair of walls took minutes on a large level
    let pairs = |sql: &str| -> Result<HashSet<(i64, i64)>, Error> {
        let mut st = db.prepare(sql)?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    };
    let held = if pin_table { pairs("SELECT ref, 0 FROM el_pin WHERE kind='wall'")? } else { HashSet::new() };
    let off = if join_table { pairs("SELECT wall, end_ FROM wall_join WHERE allowed=0")? } else { HashSet::new() };
    let stays: HashSet<i64> = moved.iter().copied().collect();
    let heights = crate::walls::levels(db)?;
    let mut levels: HashMap<i64, (Vec<Row>, Ends)> = HashMap::new();
    let mut taken: HashSet<(i64, bool)> = HashSet::new();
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
        for at in std::iter::once(level).chain(storeys(db, &heights, h)?) {
            if let std::collections::hash_map::Entry::Vacant(e) = levels.entry(at) {
                let walls = level_walls(db, at)?;
                let free = |w: &Row| w.3.abs() < 1e-9 && !stays.contains(&w.0) && !hosted.contains(&("wall".to_string(), w.0));
                let ends = Ends::new(walls.iter().copied().filter(free));
                e.insert((walls, ends));
            }
            let (rows, ends) = &levels[&at];
            for (n, end_b, p) in ends.on(a, b) {
                if held.contains(&(n, 0)) || crate::group_guard::held_end(n, end_b) || off.contains(&(n, end_b as i64)) || (at != level && own_wall_at(rows, a, b, p)) {
                    continue;
                }
                if !taken.insert((n, end_b)) {
                    continue;
                }
                let corner = if at != level {
                    None
                } else if len(sub(p, a)) <= JOIN_TOL {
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

/// Wall ends sorted by x: the ones on a segment are found without reading every wall.
struct Ends(Vec<(P, i64, bool)>);

impl Ends {
    fn new(walls: impl Iterator<Item = Row>) -> Self {
        let mut v: Vec<(P, i64, bool)> = walls.flat_map(|(n, a, b, _)| [(a, n, false), (b, n, true)]).collect();
        v.sort_by(|x, y| x.0 .0.total_cmp(&y.0 .0));
        Ends(v)
    }

    /// Ends within `JOIN_TOL` of the segment `a`-`b`, by wall id and then end a before b.
    fn on(&self, a: P, b: P) -> Vec<(i64, bool, P)> {
        let (lo, hi) = (a.0.min(b.0) - JOIN_TOL, a.0.max(b.0) + JOIN_TOL);
        let from = self.0.partition_point(|e| e.0 .0 < lo);
        let mut out: Vec<(i64, bool, P)> = self.0[from..]
            .iter()
            .take_while(|e| e.0 .0 <= hi)
            .filter(|e| seg_dist(e.0, a, b) <= JOIN_TOL)
            .map(|e| (e.1, e.2, e.0))
            .collect();
        out.sort_unstable_by_key(|e| (e.0, e.1));
        out
    }
}

/// Each joined end goes to where its wall's line meets the moved axis (a collinear one moves
/// with it); openings keep their place on the plan. A wall left without length is refused.
fn drag_joined(db: &Connection, s: &mut Snapshots, joined: &[JoinedEnd], v: P, held: bool) -> Result<(), Error> {
    let mut axes = HashMap::new();
    for j in joined {
        for w in std::iter::once(j.wall).chain(j.corner.map(|c| c.0)) {
            let r = wall_row(db, w)?;
            axes.entry(w).or_insert((r.a, r.b));
        }
    }
    let was = axes.clone();
    let ends = follow_ends(&mut axes, joined, v)?;
    if !held {
        keep_hosted(db, &was, &axes)?;
    }
    for (wall, end_b, np) in ends {
        drag_end(db, s, wall, end_b, np)?;
    }
    // the walls that followed stand elsewhere under the roof now, and so does the joined end of the moved one
    let mut ids: Vec<i64> = axes.into_keys().collect();
    ids.sort_unstable();
    crate::roof_auto::retrim_after_xf(db, s, &ids, &[], &[])
}

/// The opening or hosted element left outside a wall `was` long whose zero goes by `shift` and
/// whose length becomes `l`. One that stood outside before is not counted.
fn outside(db: &Connection, wall: i64, shift: f64, l: f64, was: f64) -> Result<Option<ModifyError>, Error> {
    let found: Option<(i64, bool)> = db
        .prepare_cached(
            "SELECT id, 0 FROM opening WHERE wall=?1 AND along > -1e-6 AND along+width < ?4+1e-6 \
             AND (along-?2 < -1e-6 OR along-?2+width > ?3+1e-6) \
             UNION ALL SELECT id, 1 FROM comp WHERE host_wall=?1 AND x > -1e-6 AND x < ?4+1e-6 \
             AND (x-?2 < -1e-6 OR x-?2 > ?3+1e-6) LIMIT 1",
        )?
        .query_row(params![wall, shift, l, was], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(found.map(|(id, hosted)| if hosted { ModifyError::ComponentOutside(id) } else { ModifyError::OpeningOutside(id) }))
}

/// Refuses new axes of straight walls that would leave a door or a hosted element outside its wall.
fn keep_hosted(db: &Connection, was: &HashMap<i64, (P, P)>, now: &HashMap<i64, (P, P)>) -> Result<(), Error> {
    let mut ids: Vec<i64> = now.iter().filter(|x| was.get(x.0) != Some(x.1)).map(|x| *x.0).collect();
    ids.sort_unstable();
    for id in ids {
        let ((a, b), (na, nb)) = (was[&id], now[&id]);
        let shift = dot(sub(na, a), unit(sub(b, a)));
        if let Some(e) = outside(db, id, shift, len(sub(nb, na)), len(sub(b, a)))? {
            return me(e);
        }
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

/// Puts one end of a wall at `np`; openings and a sloped top keep their place on the plan.
fn drag_end(db: &Connection, s: &mut Snapshots, wall: i64, end_b: bool, np: P) -> Result<(), Error> {
    let w = wall_row(db, wall)?;
    save(db, s, Target::Wall(wall))?;
    // a sloped top keeps its heights at the same plan points
    let (a, b) = if end_b { (w.a, np) } else { (np, w.b) };
    let top = crate::walls::remapped_top(db, wall, a, b, None, None)?;
    db.execute("UPDATE wall SET ax=?2,ay=?3,bx=?4,by=?5,top_profile=?6 WHERE id=?1", params![wall, a.0, a.1, b.0, b.1, top])?;
    if !end_b {
        // along runs from the start: a moved start keeps the openings where they stand
        let shift = dot(sub(np, w.a), unit(sub(w.b, w.a)));
        db.execute("UPDATE opening SET along=along-?2 WHERE wall=?1", params![wall, shift])?;
        db.execute("UPDATE comp SET x=x-?2 WHERE host_wall=?1", params![wall, shift])?;
    }
    let shift = if end_b { 0.0 } else { dot(sub(np, w.a), unit(sub(w.b, w.a))) };
    crate::wall_frame::stretch(db, wall, shift, len(sub(w.b, w.a)), len(sub(b, a)))?;
    Ok(())
}

/// Why a wall at a pulled corner, or a beam on what moved, stayed where it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stayed {
    Pinned,
    JoinOff,
    /// Its new length would cut a hosted opening or leave no wall.
    NoRoom,
    /// Its start would move under a pinned opening or hosted element.
    PinnedHosted,
    /// It or the wall it ends on is curved: such ends are not carried along.
    Curved,
    /// A beam, not a wall: it rested on what moved and is pinned.
    PinnedBeam,
    /// It is an element of a group, which changes only as a whole.
    Grouped,
    /// A beam, not a wall: it rested on what moved and is an element of a group.
    GroupedBeam,
    /// An opening, not a wall: its distribution took it further above the top of its wall.
    AboveTop,
    /// Free to follow, but the wall it ended on no longer reaches it.
    OffEnd,
}

thread_local! {
    static LEFT_OPEN: std::cell::RefCell<Vec<(i64, Stayed)>> = const { std::cell::RefCell::new(vec![]) };
}

/// Walls left with an open corner, pinned beams left behind and openings above their wall, by wall moves and reshapes since the last take on this thread.
pub fn take_left_open() -> Vec<(i64, Stayed)> {
    let mut v = LEFT_OPEN.with(|l| std::mem::take(&mut *l.borrow_mut()));
    // a drafted step runs more than once
    let mut seen = std::collections::HashSet::new();
    let of = |s: Stayed| match s {
        Stayed::PinnedBeam | Stayed::GroupedBeam => "beam",
        Stayed::AboveTop => "opening",
        _ => "wall",
    };
    v.retain(|x| seen.insert((x.0, of(x.1))));
    v
}

pub(crate) fn note_left(v: &[(i64, Stayed)]) {
    LEFT_OPEN.with(|l| l.borrow_mut().extend_from_slice(v));
}

fn pinned(db: &Connection, kind: &str, id: i64) -> Result<bool, Error> {
    let table: i64 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='el_pin'", [], |r| r.get(0))?;
    Ok(table > 0 && crate::groups::is_pinned_in(db, kind, id)?)
}

/// Why the end of a wall joined to a moved one stays, whatever its join.
fn kept(db: &Connection, wall: i64, end_b: bool) -> Result<Option<Stayed>, Error> {
    if pinned(db, "wall", wall)? {
        return Ok(Some(Stayed::Pinned));
    }
    Ok(crate::group_guard::held_end(wall, end_b).then_some(Stayed::Grouped))
}

type Row = (i64, P, P, f64);

fn level_walls(db: &Connection, level: i64) -> Result<Vec<Row>, Error> {
    let mut st = db.prepare_cached("SELECT id,ax,ay,bx,by,bulge FROM wall WHERE level=?1 ORDER BY id")?;
    let rows = st
        .query_map([level], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?), r.get(5)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// Whether `p` lies on the axis of a straight or curved wall, its ends included.
fn on_axis(p: P, a: P, b: P, bulge: f64) -> bool {
    if bulge.abs() < 1e-9 {
        return len(sub(b, a)) > 1e-9 && seg_dist(p, a, b) <= JOIN_TOL;
    }
    let tol = Tol { length: JOIN_TOL, ..Tol::default() };
    len(sub(p, a)) <= JOIN_TOL
        || len(sub(p, b)) <= JOIN_TOL
        || ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), bulge, Tol::default()).is_ok_and(|x| x.contains(v2(p.0, p.1), tol).is_some())
}

/// Unit direction in which the axis of a wall runs through its end: the tangent of an arc there.
fn end_dir(a: P, b: P, bulge: f64, end_b: bool) -> P {
    if bulge.abs() >= 1e-9 {
        if let Ok(x) = ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), bulge, Tol::default()) {
            let t = x.tangent_at(if end_b { x.length() } else { 0.0 });
            return (t.x, t.y);
        }
    }
    unit(sub(b, a))
}

/// Walls with an end on one of the walls about to change that the new axes `new` leave behind
/// because they do not follow: pinned, join disallowed, curved or a piece of a spline wall, or
/// because the new axis ends short of them. `bent` holds the new bulges, None where they stay. Read before
/// the change is written; shared by every edit of a wall axis.
fn left_behind(db: &Connection, new: &[(i64, P, P)], bent: Option<&[f64]>) -> Result<Vec<(i64, Stayed)>, Error> {
    let changed: std::collections::HashSet<i64> = new.iter().map(|x| x.0).collect();
    let mut levels: HashMap<i64, Vec<Row>> = HashMap::new();
    // per level the old axes there, and whether each is of a wall of that level
    let mut old: HashMap<i64, Vec<(P, P, f64, bool)>> = HashMap::new();
    let mut now: Vec<(P, P, f64)> = vec![];
    let mut before: Vec<(i64, WallRow)> = vec![];
    let heights = crate::walls::levels(db)?;
    for (k, x) in new.iter().enumerate() {
        let level: i64 = db.query_row("SELECT level FROM wall WHERE id=?1", [x.0], |r| r.get(0))?;
        let w = wall_row(db, x.0)?;
        now.push((x.1, x.2, bent.map_or(w.bulge, |b| b[k])));
        for at in std::iter::once(level).chain(storeys(db, &heights, x.0)?) {
            old.entry(at).or_default().push((w.a, w.b, w.bulge, at == level));
            if let std::collections::hash_map::Entry::Vacant(e) = levels.entry(at) {
                e.insert(level_walls(db, at)?);
            }
        }
        before.push((level, w));
    }
    let place: HashMap<i64, usize> = new.iter().enumerate().map(|(k, x)| (x.0, k)).collect();
    // an end that still stands on another wall of its storey is no open joint
    let held = |level: i64, n: i64, p: P| {
        levels[&level].iter().filter(|o| o.0 != n).any(|o| {
            let (a, b, bulge) = place.get(&o.0).map_or((o.1, o.2, o.3), |&k| now[k]);
            on_axis(p, a, b, bulge)
        })
    };
    let mut out: Vec<(i64, Stayed)> = vec![];
    for (level, was) in &old {
        let walls = &levels[level];
        let by_id: HashMap<i64, &Row> = walls.iter().map(|w| (w.0, w)).collect();
        let ends = Ends::new(walls.iter().copied().filter(|o| !changed.contains(&o.0)));
        let mut touched: Vec<(i64, bool, bool)> = vec![];
        for &(a, b, bulge, own) in was.iter().filter(|x| len(sub(x.1, x.0)) > 1e-9) {
            if bulge.abs() < 1e-9 {
                let met = ends.on(a, b).into_iter().filter(|e| own || !own_wall_at(walls, a, b, e.2));
                touched.extend(met.map(|e| (e.0, e.1, false)));
            } else {
                touched.extend(ends.0.iter().filter(|e| on_axis(e.0, a, b, bulge)).map(|e| (e.1, e.2, true)));
            }
        }
        // an end on a straight and on a curved wall counts as on the straight one: that one it follows
        touched.sort_unstable();
        touched.dedup_by_key(|x| (x.0, x.1));
        for (n, end_b, on_arc) in touched {
            let &(_, na, nb, bulge) = by_id[&n];
            let p = if end_b { nb } else { na };
            if out.iter().any(|x| x.0 == n) || now.iter().any(|x| on_axis(p, x.0, x.1, x.2)) {
                continue;
            }
            // the two halves of a wall running through a node never move
            let dir = end_dir(na, nb, bulge, end_b);
            let through = walls.iter().any(|o| {
                o.0 != n
                    && !changed.contains(&o.0)
                    && [(o.1, false), (o.2, true)]
                        .iter()
                        .any(|e| len(sub(e.0, p)) <= JOIN_TOL && cross(dir, end_dir(o.1, o.2, o.3, e.1)).abs() < 1e-6)
            });
            let spline = crate::wall_spline::refuse_piece(db, n).is_err();
            if through {
                continue;
            }
            if let Some(why) = kept(db, n, end_b)? {
                out.push((n, why));
            } else if spline || join_off(db, n, end_b)? {
                out.push((n, Stayed::JoinOff));
            } else if on_arc || bulge.abs() > 1e-9 {
                out.push((n, Stayed::Curved));
            } else if !held(*level, n, p) {
                out.push((n, Stayed::OffEnd));
            }
        }
    }
    // a wall that follows goes along its own line: it may meet the new axis beyond its end
    for (k, x) in new.iter().enumerate() {
        let (level, w) = &before[k];
        let (da, db) = (sub(x.1, w.a), sub(x.2, w.b));
        if len(da) > JOIN_TOL && len(sub(da, db)) <= JOIN_TOL {
            continue;
        }
        let met = |p: P| before.iter().enumerate().any(|(i, o)| i != k && o.0 == *level && on_axis(p, o.1.a, o.1.b, o.1.bulge));
        let open = |p: P, q: P| met(p) && !now.iter().enumerate().any(|(i, n)| i != k && on_axis(q, n.0, n.1, n.2)) && !held(*level, x.0, q);
        if !out.iter().any(|o| o.0 == x.0) && (open(w.a, x.1) || open(w.b, x.2)) {
            out.push((x.0, Stayed::OffEnd));
        }
    }
    out.sort_unstable_by_key(|x| x.0);
    Ok(out)
}

/// Walls whose end leaves the axis of `wall` when it takes the bulge `bulge`.
pub(crate) fn left_by_bend(db: &Connection, wall: i64, bulge: f64) -> Result<Vec<(i64, Stayed)>, Error> {
    let w = wall_row(db, wall)?;
    left_behind(db, &[(wall, w.a, w.b)], Some(&[bulge]))
}

/// Refuses a bend that would leave a door or a hosted element beyond the end of its wall.
pub(crate) fn keep_on_bend(db: &Connection, wall: i64, bulge: f64) -> Result<(), Error> {
    let (w, t) = (wall_row(db, wall)?, Target::Wall(wall));
    let was = axis_len(&w, t)?;
    match outside(db, wall, 0.0, axis_len(&WallRow { bulge, ..w }, t)?, was)? {
        Some(e) => me(e),
        None => Ok(()),
    }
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
    if outside(db, wall, shift, l, len(sub(w.b, w.a)))?.is_some() {
        return Ok(Some(Stayed::NoRoom));
    }
    if shift.abs() > 1e-9 && pinned_on(db, wall)?.is_some() {
        return Ok(Some(Stayed::PinnedHosted));
    }
    Ok(None)
}

/// A pinned opening or component on the wall.
fn pinned_on(db: &Connection, wall: i64) -> Result<Option<(&'static str, i64)>, Error> {
    for (kind, sql) in [("opening", "SELECT id FROM opening WHERE wall=?1"), ("comp", "SELECT id FROM comp WHERE host_wall=?1")] {
        let mut st = db.prepare_cached(sql)?;
        let ids: Vec<i64> = st.query_map([wall], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for id in ids {
            if pinned(db, kind, id)? {
                return Ok(Some((kind, id)));
            }
        }
    }
    Ok(None)
}

/// A free straight neighbour at a pulled corner keeps its direction: its line goes through the new
/// corner (walls joined to it follow as for a move) and its end is lengthened or shortened there.
/// The second half of a wall running through the node never moves.
fn plan_reshape(db: &Connection, id: i64, a: (f64, f64), b: (f64, f64)) -> Result<Reshape, Error> {
    let w = wall_row(db, id)?;
    let mut st = db.prepare(
        "SELECT id,ax,ay,bx,by,bulge FROM wall WHERE id<>?1 AND level=(SELECT level FROM wall WHERE id=?1) ORDER BY id",
    )?;
    let others: Vec<(i64, P, P, f64)> = st
        .query_map([id], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?), r.get(5)?)))?
        .collect::<Result<_, _>>()?;
    let straight: Vec<(i64, P, P)> = others
        .into_iter()
        .filter(|o| o.3.abs() < 1e-9 && len(sub(o.2, o.1)) > 1e-9)
        .map(|o| (o.0, o.1, o.2))
        .collect();
    let at = |p: P, q: P| len(sub(p, q)) <= JOIN_TOL;
    let mut out = Reshape { axes: vec![(id, a, b)], stayed: vec![] };
    for (end_b, p, q) in [(false, w.a, a), (true, w.b, b)] {
        let d = sub(q, p);
        if len(d) < 1e-9 {
            continue;
        }
        let node: Vec<Met> = straight
            .iter()
            .filter(|o| at(o.1, p) || at(o.2, p))
            .map(|&(wall, a, b)| Met { wall, end_b: at(b, p), a, b })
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
            if let Some(why) = kept(db, m.wall, m.end_b)? {
                out.stayed.push((m.wall, why));
                continue;
            }
            match neighbour_axes(db, m, q, shift, far, &node, &out.axes)? {
                Ok(plan) => {
                    for x in plan {
                        match out.axes.iter_mut().find(|y| y.0 == x.0) {
                            Some(y) => *y = x,
                            None => out.axes.push(x),
                        }
                    }
                }
                Err(why) => out.stayed.push((m.wall, why)),
            }
        }
    }
    // walls ending on the pulled wall's body stay on it when it turns, on every storey it stands through
    let mut body: Vec<(i64, P, P, bool)> = vec![];
    if w.bulge.abs() < 1e-9 && len(sub(w.b, w.a)) > 1e-9 {
        body.extend(straight.iter().map(|o| (o.0, o.1, o.2, true)));
        for at in storeys(db, &crate::walls::levels(db)?, id)? {
            let rows = level_walls(db, at)?;
            let stands = |p: P| seg_dist(p, w.a, w.b) <= JOIN_TOL && !own_wall_at(&rows, w.a, w.b, p);
            let ends_here = |o: &&Row| o.3.abs() < 1e-9 && len(sub(o.2, o.1)) > 1e-9 && (stands(o.1) || stands(o.2));
            body.extend(rows.iter().filter(ends_here).map(|o| (o.0, o.1, o.2, false)));
        }
    }
    for &(n, na, nb, own) in &body {
        if out.axes.iter().any(|x| x.0 == n) {
            continue;
        }
        let (mut ea, mut eb) = (na, nb);
        for end_b in [false, true] {
            let (e, o) = if end_b { (nb, na) } else { (na, nb) };
            let corner = own && (at(e, w.a) || at(e, w.b));
            if seg_dist(e, w.a, w.b) > JOIN_TOL || corner || join_off(db, n, end_b)? {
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
        if let Some(why) = kept(db, n, ea == na)? {
            out.stayed.push((n, why));
        } else if len(sub(eb, ea)) < 1e-3 {
            out.stayed.push((n, Stayed::NoRoom));
        } else if let Some(why) = blocked(db, n, ea, eb)? {
            out.stayed.push((n, why));
        } else {
            out.axes.push((n, ea, eb));
        }
    }
    Ok(out)
}

/// New axes of the neighbour `m` and of the walls that follow its shift, or why it stays.
fn neighbour_axes(
    db: &Connection,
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
        let joined: Vec<JoinedEnd> = joined_ends(db, &[Target::Wall(m.wall)])?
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
    plan.extend(changed.into_iter().map(|x| (x, axes[&x].0, axes[&x].1)));
    for &(wall, a, b) in &plan {
        if let Some(why) = blocked(db, wall, a, b)? {
            return Ok(Err(why));
        }
    }
    Ok(Ok(plan))
}

/// How far a pull of the start alone along the wall moves the zero of its positions. A wall
/// turned to another direction keeps its positions: there is no old place on it to hold.
fn pulled_start(w: &WallRow, na: P, nb: P) -> Result<f64, Error> {
    let (old, new) = (sub(w.b, w.a), sub(nb, na));
    if nb != w.b || na == w.a || len(old) < 1e-9 || len(new) < 1e-9 {
        return Ok(0.0);
    }
    let (u, v, d) = (unit(old), unit(new), sub(na, w.a));
    // a start put sideways is one half of a move, not a pull
    if dot(u, v) < PULL_COS || dot(d, u).abs() < cross(d, u).abs() {
        return Ok(0.0);
    }
    if w.bulge == 0.0 {
        return Ok(dot(d, u));
    }
    let t = Target::Wall(0);
    Ok(axis_len(w, t)? - axis_len(&WallRow { a: na, b: nb, bulge: w.bulge }, t)?)
}

/// Cosine of 10 degrees: up to here a pulled start lengthens or shortens the wall, beyond it turns it.
const PULL_COS: f64 = 0.984_807_753;

impl Model {
    /// The ends of a wall put at `a` and `b`, the walls joined to them following (one operation).
    /// Returns the walls that stayed, their corner now open, and why.
    pub fn reshape_wall(&mut self, id: i64, a: (f64, f64), b: (f64, f64)) -> Result<Vec<(i64, Stayed)>, Error> {
        crate::wall_spline::refuse_piece(&self.db, id)?;
        self.keeps_hosted(id, a, b)?;
        let _held = self.hold_groups()?;
        let mut plan = plan_reshape(&self.db, id, a, b)?;
        for x in left_behind(&self.db, &plan.axes, None)? {
            if !plan.stayed.iter().any(|s| s.0 == x.0) {
                plan.stayed.push(x);
            }
        }
        let ts: Vec<Target> = plan.axes.iter().map(|x| Target::Wall(x.0)).collect();
        let stayed = self.mep_follow("wall_axis", &ts, false, |m| m.write_reshape(id, plan))?;
        note_left(&stayed);
        Ok(stayed)
    }

    fn write_reshape(&mut self, id: i64, plan: Reshape) -> Result<Vec<(i64, Stayed)>, Error> {
        self.op("wall_axis", |db| {
            let mut inv = Inv::default();
            let mut ids = vec![];
            for &(wall, na, nb) in &plan.axes {
                // openings and hosted elements keep their place on the plan
                let w = wall_row(db, wall)?;
                let shift = if wall != id {
                    dot(sub(na, w.a), unit(sub(w.b, w.a)))
                } else {
                    pulled_start(&w, na, nb)?
                };
                if shift.abs() > 1e-9 {
                    inv = inv.restore(db, "opening", "wall", wall)?;
                    inv = inv.restore(db, "comp", "host_wall", wall)?;
                    db.execute("UPDATE opening SET along=along-?2 WHERE wall=?1", params![wall, shift])?;
                    db.execute("UPDATE comp SET x=x-?2 WHERE host_wall=?1", params![wall, shift])?;
                }
                for table in ["wall_sweep", "wall_profile"] {
                    if crate::wall_edit::has_table(db, table)? {
                        inv = inv.restore(db, table, "wall", wall)?;
                    }
                }
                let before = crate::wall_frame::length(db, wall)?;
                inv = crate::walls::write_axis(db, inv, wall, na, nb)?;
                crate::wall_frame::stretch(db, wall, shift, before, crate::wall_frame::length(db, wall)?)?;
                ids.push(wall);
            }
            let inv = inv.then(crate::constraints::propagate(db, &ids)?);
            Ok((plan.stayed, id, inv))
        })
    }

    /// Refuses a pull that would leave a door or a hosted element of the wall outside it. Held
    /// steps are checked when they are settled: a later one may put the door back inside.
    fn keeps_hosted(&self, id: i64, a: P, b: P) -> Result<(), Error> {
        let w = wall_row(&self.db, id)?;
        if self.regen.held || len(sub(b, a)) < 1e-9 {
            return Ok(());
        }
        let t = Target::Wall(id);
        let l = axis_len(&WallRow { a, b, bulge: w.bulge }, t)?;
        match outside(&self.db, id, pulled_start(&w, a, b)?, l, axis_len(&w, t)?)? {
            Some(e) => me(e),
            None => Ok(()),
        }
    }

    /// The axes [`Self::reshape_wall`] would write, without writing: the drag preview. Refused
    /// where the pull would leave a door outside the wall.
    pub fn reshape_preview(&self, id: i64, a: (f64, f64), b: (f64, f64)) -> Result<Vec<(i64, P, P)>, Error> {
        self.keeps_hosted(id, a, b)?;
        let _held = self.hold_groups()?;
        Ok(plan_reshape(&self.db, id, a, b)?.axes)
    }
}

impl Model {
    fn modify<T>(
        &mut self,
        kind: &str,
        f: impl FnOnce(&Connection, &mut Snapshots) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let out = self.batch_in(kind, &TABLES, |db, s| {
            let out = f(db, s)?;
            crate::constraints::verify(db)?;
            Ok(out)
        });
        self.let_go += carry::drain(&self.db);
        self.loose_groups.extend(crate::groups::drain_loose(&self.db));
        out
    }

    /// Move by vector `v`. Ends of other walls joined to a moved wall and ends of beams on a
    /// moved column or wall go along.
    pub fn move_elements(&mut self, ts: &[Target], v: P) -> Result<(), Error> {
        self.move_as("wall_move", ts, v)
    }

    fn move_as(&mut self, kind: &str, ts: &[Target], v: P) -> Result<(), Error> {
        let _held = self.hold_groups()?;
        // a refused preview is a refused move: the move itself says why
        let mut left = match self.move_preview(ts, v) {
            Ok(axes) => {
                // walls on a moved form go with it
                let along = crate::whole_level::carried(&self.db, ts)?;
                let mut left = left_behind(&self.db, &axes, None)?;
                left.retain(|x| !along.contains(&("wall".to_string(), x.0)));
                left
            }
            Err(_) => vec![],
        };
        let held = self.regen.held;
        let beams = self.mep_follow(kind, ts, false, |m| {
            m.modify(kind, |db, s| {
                validate(db, ts)?;
                let joined = joined_ends(db, ts)?;
                let carried = beams::carried(db, ts)?;
                apply(db, s, ts, Xf::translate(v), false)?;
                drag_joined(db, s, &joined, v, held)?;
                beams::follow(db, s, &carried, v)
            })
        })?;
        let why = |b| if crate::group_guard::held("beam", b) { Stayed::GroupedBeam } else { Stayed::PinnedBeam };
        left.extend(beams.into_iter().map(|b| (b, why(b))));
        note_left(&left);
        Ok(())
    }

    /// Move by `v` that lets go of the joins: walls, beams, pipes, ducts and trays outside `ts`
    /// stay where they are. A device hosted on a moved element goes with it and keeps its runs.
    pub fn move_disjoined(&mut self, ts: &[Target], v: P) -> Result<(), Error> {
        let mut hosted = vec![];
        for &t in ts {
            hosted.extend(self.hung_on(t)?.into_iter().filter(|c| !ts.contains(&Target::Component(*c))));
        }
        self.keep_joined("wall_move", &hosted, |m| {
            m.modify("wall_move", |db, s| {
                validate(db, ts)?;
                apply(db, s, ts, Xf::translate(v), false).map(|_| ())
            })
        })
    }

    /// What `move_elements(ts, v)` would do to walls, without writing: the new axis of each
    /// moved straight wall and of each joined wall that follows it. Refused like the move.
    pub fn move_preview(&self, ts: &[Target], v: P) -> Result<Vec<(i64, P, P)>, Error> {
        Xf::translate(v).checked()?;
        let _held = self.hold_groups()?;
        let db = &self.db;
        validate(db, ts)?;
        let joined = joined_ends(db, ts)?;
        let mut axes: HashMap<i64, (P, P)> = HashMap::new();
        let mut order = vec![];
        let moved: Vec<i64> = ts.iter().filter_map(|t| if let Target::Wall(i) = t { Some(*i) } else { None }).collect();
        let picked: HashSet<i64> = moved.iter().copied().collect();
        for w in moved.into_iter().chain(joined.iter().map(|j| j.wall)) {
            if axes.contains_key(&w) {
                continue;
            }
            let r = wall_row(db, w)?;
            let mv = picked.contains(&w);
            axes.insert(w, if mv { (add(r.a, v), add(r.b, v)) } else { (r.a, r.b) });
            order.push(w);
        }
        let was = axes.clone();
        follow_ends(&mut axes, &joined, v)?;
        if !self.regen.held {
            keep_hosted(db, &was, &axes)?;
        }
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
            let all = ordered(&with_parts(db, ts)?);
            // the next edit of a spline wall writes its pieces anew from its own row
            let walls: Vec<i64> = all.iter().filter_map(|t| if let Target::Wall(w) = t { Some(*w) } else { None }).collect();
            for (id, _) in crate::wall_spline::whole_groups(db, &walls)? {
                s.save(db, "wall_spline", "id", id)?;
            }
            for &t in &all {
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
            crate::wall_spline::follow_pieces(db, &walls)?;
            crate::roof_auto::retrim_after_xf(db, s, &walls, &roofs_of(&all), &[])
        })
    }

    /// Splits a slab by the line through `a` and `b` into two slabs of its type, offset,
    /// slope and parameters; each opening goes with the side it lies on. One undo step.
    /// Returns the new slab (the part left of a→b); the slab itself keeps the right part.
    pub fn split_slab(&mut self, slab: i64, a: P, b: P) -> Result<i64, Error> {
        let open = self.cut_in("slab", slab)?;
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
            let new = apply_elements(db, s, &[t], Xf::translate((0.0, 0.0)), true)?.0;
            // a part cut off is no copy of the person's
            s.5 = Default::default();
            let Some(&Target::Slab(n)) = new.first() else {
                return Err(Error::Invalid(format!("slab {slab}: the copy failed")));
            };
            crate::stair_well::follow::slab_split(db, slab, n)?;
            save(db, s, t)?;
            write_rings(db, slab, &right)?;
            write_rings(db, n, &left)?;
            if let (Some((_, outline)), Some((_, kept))) = (left.first(), right.first()) {
                if let Some((_, whole)) = rings.first() {
                    crate::roof_edge::taper_split(db, slab, n, whole, outline)?;
                }
                carry::split(db, s, slab, n, outline, kept)?;
            }
            crate::groups::parts_join(db, s, open, ("slab", slab), &[n])?;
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
            for (k, v) in vs.iter().enumerate() {
                out.extend(crate::tick::part(k, vs.len(), || apply(db, s, ts, Xf::translate(*v), true))?);
            }
            copies_clear(db, s, &out)?;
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
                copies_clear(db, s, &out)?;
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
                copies_clear(db, s, &out)?;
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
                let xf = Xf::translate(scale(step, k as f64));
                out.extend(crate::tick::part(k - 1, count - 1, || apply(db, s, ts, xf, true))?);
            }
            copies_clear(db, s, &out)?;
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
                let xf = Xf::rotate(c, step * k as f64);
                out.extend(crate::tick::part(k - 1, count - 1, || apply(db, s, ts, xf, true))?);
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
            carry::relink(db, &[("wall", id, n)])?;
            crate::roof_auto::retrim_after_xf(db, s, &[n], &[], &[n])?;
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
    /// exactly on the corner is refused. With both clicks a curved wall goes along its circle.
    pub fn trim_corner_at(
        &mut self,
        w1: i64,
        w2: i64,
        click1: Option<P>,
        click2: Option<P>,
    ) -> Result<(), Error> {
        if let (Some(p), Some(q)) = (click1, click2) {
            if bent(&self.db, w1)? || bent(&self.db, w2)? {
                let of = Target::Wall;
                return self.trim_line(LineAt { of: of(w1), at: p }, LineAt { of: of(w2), at: q });
            }
        }
        let left = self.modify("wall_trim_corner", |db, s| {
            let ends = corner_ends(db, w1, w2, click1, click2)?;
            write_trim(db, s, &ends)
        })?;
        note_left(&left);
        Ok(())
    }

    /// The axes [`Self::trim_corner_at`] would write, without writing. Refused like it.
    pub fn trim_corner_preview(&self, w1: i64, w2: i64, click1: Option<P>, click2: Option<P>) -> Result<Vec<(i64, P, P)>, Error> {
        self.trim_allowed(&corner_ends(&self.db, w1, w2, click1, click2)?)
    }

    /// Trim/extend a straight wall to the reference line (nearest end).
    pub fn trim_to(&mut self, wall: i64, r: Reference) -> Result<(), Error> {
        self.trim_to_at(wall, r, None)
    }

    /// Like `trim_to`; with a click point and a boundary crossing the wall, the clicked part
    /// is kept and the other end moves to the boundary. A boundary outside the wall extends
    /// the nearest end; a click exactly on the boundary is refused. With a click and a wall as
    /// the boundary either may be curved.
    pub fn trim_to_at(&mut self, wall: i64, r: Reference, click: Option<P>) -> Result<(), Error> {
        if let (&Reference::Wall(o), Some(p)) = (&r, click) {
            if bent(&self.db, wall)? || bent(&self.db, o)? {
                let of = Target::Wall;
                return self.extend_line(LineAt { of: of(wall), at: p }, LineAt { of: of(o), at: p });
            }
        }
        let left = self.modify("wall_trim", |db, s| {
            let end = trim_end(db, wall, r, click)?;
            write_trim(db, s, &[end])
        })?;
        note_left(&left);
        Ok(())
    }

    /// The axis [`Self::trim_to_at`] would write, without writing. Refused like it.
    pub fn trim_preview(&self, wall: i64, r: Reference, click: Option<P>) -> Result<Vec<(i64, P, P)>, Error> {
        self.trim_allowed(&[trim_end(&self.db, wall, r, click)?])
    }

    /// The trimmed axes, refused by the constraints and the groups as the write is.
    fn trim_allowed(&self, ends: &[TrimEnd]) -> Result<Vec<(i64, P, P)>, Error> {
        let new = trimmed(&self.db, ends)?;
        crate::constraints::verify_with(&self.db, &new)?;
        let mut changed = vec![];
        for &(id, a, b) in &new {
            let w = wall_row(&self.db, id)?;
            if (a, b) != (w.a, w.b) {
                changed.push(id);
            }
        }
        self.group_guard.may_change(&self.db, &changed)?;
        Ok(new)
    }

    /// Splits a wall at point `p` (projected onto the axis): openings stay on their parts,
    /// dimensions to end b move to the new part. Returns the id of the right part.
    pub fn split_wall_at(&mut self, wall: i64, p: P) -> Result<i64, Error> {
        let open = self.cut_in("wall", wall)?;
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
            let new = split_t_in(db, s, wall, t)?;
            crate::groups::parts_join(db, s, open, ("wall", wall), &[new])?;
            Ok(new)
        })
    }

    /// Splits a wall into `n` parts of equal axis length in one journal entry (one undo).
    /// Returns the ids of all parts in order from end a; the first part keeps the wall id.
    pub fn divide_wall(&mut self, wall: i64, n: usize) -> Result<Vec<i64>, Error> {
        if !(2..=MAX_DIVIDE).contains(&n) {
            return Err(Error::Invalid(format!("divide: parts {n} outside 2..={MAX_DIVIDE}")));
        }
        let open = self.cut_in("wall", wall)?;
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
            crate::groups::parts_join(db, s, open, ("wall", wall), &out[1..])?;
            Ok(out)
        })
    }
}

/// A wall end and the point a trim puts it at.
type TrimEnd = (i64, bool, P);

/// Which end of `w` goes to `p`, a point of its line: with a click and `p` inside the wall the
/// clicked part is kept, else the nearest end goes.
fn end_to(w: &WallRow, p: P, click: Option<P>) -> Result<bool, Error> {
    let Some(c) = click else {
        return Ok(near_end(w, p));
    };
    let (u, l) = (unit(sub(w.b, w.a)), len(sub(w.b, w.a)));
    let (tp, tc) = (dot(sub(p, w.a), u), dot(sub(c, w.a), u));
    let eps = Tol::default().length;
    if !(tp > eps && tp < l - eps) {
        return Ok(near_end(w, p));
    }
    if (tc - tp).abs() < eps {
        return me(ModifyError::OnBoundary);
    }
    Ok(tc < tp)
}

fn corner_ends(db: &Connection, w1: i64, w2: i64, click1: Option<P>, click2: Option<P>) -> Result<[TrimEnd; 2], Error> {
    let (a, b) = (straight(db, w1, "trim")?, straight(db, w2, "trim")?);
    if w1 == w2 {
        return me(ModifyError::Parallel);
    }
    let p = intersect(a.a, sub(a.b, a.a), b.a, sub(b.b, b.a)).ok_or(Error::Modify(ModifyError::Parallel))?;
    Ok([(w1, end_to(&a, p, click1)?, p), (w2, end_to(&b, p, click2)?, p)])
}

fn trim_end(db: &Connection, wall: i64, r: Reference, click: Option<P>) -> Result<TrimEnd, Error> {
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
    let p = intersect(w.a, sub(w.b, w.a), q, d).ok_or(Error::Modify(ModifyError::Parallel))?;
    Ok((wall, end_to(&w, p, click)?, p))
}

fn bent(db: &Connection, wall: i64) -> Result<bool, Error> {
    Ok(wall_row(db, wall)?.bulge != 0.0)
}

/// Refuses a part of a wall, `l` long from `shift` on its axis of length `was`, that would be no
/// wall or lose a door; `moves`: its axis changes, so a pin holds it.
fn keep_part(db: &Connection, id: i64, shift: f64, l: f64, was: f64, moves: bool) -> Result<(), Error> {
    if l < Tol::default().length {
        return me(ModifyError::Degenerate(Target::Wall(id)));
    }
    if let Some(e) = outside(db, id, shift, l, was)? {
        return me(e);
    }
    let held = if moves && pinned(db, "wall", id)? {
        Some(("wall", id))
    } else if shift.abs() > 1e-9 {
        pinned_on(db, id)?
    } else {
        None
    };
    match held {
        Some((kind, id)) => Err(Error::Invalid(format!("{}: {kind} {id}", crate::groups::PINNED_MSG))),
        None => Ok(()),
    }
}

/// The axes of the trimmed walls; refused where a wall would vanish or lose a door, or a pin holds it.
fn trimmed(db: &Connection, ends: &[TrimEnd]) -> Result<Vec<(i64, P, P)>, Error> {
    let mut out = vec![];
    for &(id, end_b, p) in ends {
        crate::wall_spline::refuse_piece(db, id)?;
        let w = wall_row(db, id)?;
        let u = unit(sub(w.b, w.a));
        let (a, b) = if end_b { (w.a, p) } else { (p, w.b) };
        let l = dot(sub(b, a), u);
        keep_part(db, id, dot(sub(a, w.a), u), l, len(sub(w.b, w.a)), (a, b) != (w.a, w.b))?;
        out.push((id, a, b));
    }
    Ok(out)
}

/// Writes a trim and returns the walls whose joint it cut off.
fn write_trim(db: &Connection, s: &mut Snapshots, ends: &[TrimEnd]) -> Result<Vec<(i64, Stayed)>, Error> {
    let left = left_behind(db, &trimmed(db, ends)?, None)?;
    for &(id, end_b, p) in ends {
        save(db, s, Target::Wall(id))?;
        set_end(db, id, end_b, p)?;
    }
    let ids: Vec<i64> = ends.iter().map(|e| e.0).collect();
    crate::roof_auto::retrim_after_xf(db, s, &ids, &[], &[])?;
    Ok(left)
}

/// Upper bound for [`Model::divide_wall`]: keeps one call from flooding the model.
pub const MAX_DIVIDE: usize = 100;

/// Splits a wall at distance `t` along the axis inside an open edit: wall snapshot, split,
/// dimensions to end b, to a corner or a grid past the cut move to the new part. Returns the id of
/// the new (right) part.
fn split_t_in(db: &Connection, s: &mut Snapshots, wall: i64, t: f64) -> Result<i64, Error> {
    save(db, s, Target::Wall(wall))?;
    let whole = wall_row(db, wall)?;
    // the straight wall meets the line through `q` along `e` past the cut
    let past = |q: P, e: P| {
        let d = unit(sub(whole.b, whole.a));
        let den = cross(d, e);
        whole.bulge == 0.0 && den.abs() > 1e-12 * len(e) && cross(sub(q, whole.a), e) / den > t
    };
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
    for table in ["wall_profile", "wall_join"] {
        if crate::wall_edit::has_table(db, table)? {
            s.save(db, table, "wall", wall)?;
            s.watermark(db, table)?;
        }
    }
    for (id, _) in crate::wall_frame::sweeps_on(db, wall)? {
        s.save(db, "sweep", "id", id)?;
    }
    let frames = carry::footing_frames(db, wall)?;
    let (new, _) = split_in(db, wall, t)?;
    carry::split_wall(db, s, wall, new, t, &frames)?;
    for (d, refs) in dims {
        let mut rs = parse_refs(&refs)?;
        let mut hit = false;
        // the other side of an angle
        let mut other = None;
        for r in &rs {
            if let DimRef::AxisLine { wall: x } = r {
                if *x != wall {
                    other = wall_row(db, *x).ok();
                }
            }
        }
        for r in &mut rs {
            match r {
                DimRef::AxisLine { wall: x } if *x == wall => {
                    if other.as_ref().is_some_and(|o| past(o.a, sub(o.b, o.a))) {
                        *x = new;
                        hit = true;
                    }
                }
                DimRef::GridAt { grid, wall: x, .. } if *x == wall => {
                    let line: Option<(P, P)> = db
                        .query_row("SELECT ax,ay,bx,by FROM grid WHERE id=?1", [*grid], |r| {
                            Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?)))
                        })
                        .optional()?;
                    if line.is_some_and(|(a, b)| past(a, sub(b, a))) {
                        *x = new;
                        hit = true;
                    }
                }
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
    /// and the element moves along the normal as in `move_elements`: what is joined to it follows.
    pub fn align(&mut self, e: AlignEdge, a: P, b: P) -> Result<(), Error> {
        let db = &self.db;
        let (target, v) = {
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
            (target, scale(n, dot(sub(a, p), n)))
        };
        self.move_as("wall_align", &[target], v)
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
#[path = "modify_beams.rs"]
mod beams;
#[path = "modify_along.rs"]
mod along;
pub use along::{Along, GoesWith};
#[path = "modify_unite.rs"]
mod unite;
#[path = "modify_carry.rs"]
mod carry;
pub(crate) use carry::flip as flip_wall_parts;
pub use line_ops::{Kept, Line, LineAt, LINE_KINDS};
pub use pattern::{
    path_preview, surface_preview, GridDiv, PathCount, PatternFace, PatternPlacement,
    PatternPreview, SurfaceUp, MAX_PATTERN_COPIES,
};

#[cfg(test)]
#[path = "modify_tests.rs"]
mod tests;
