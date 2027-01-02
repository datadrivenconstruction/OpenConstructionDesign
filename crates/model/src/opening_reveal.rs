// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where a door or window sits across its wall and how the wall overlaps its frame
//! (schema 69, additive): `opening.reveal`, NULL for an opening of an earlier file, which stays
//! in the middle of the axis with its square hole. The place is a rule, not a number: the
//! component follows it when the wall is flipped or takes another type ([`place_fills`]). The
//! shape of the hole is worked out once, with the walls ([`of_wall`]); body and quantities read it.

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use ddc_geom::csg::Body;
pub use ddc_geom::reveal::Laps;
use ddc_geom::reveal::{cells, delta, reach, Cell, RevealHole};
use ddc_geom::arc::BulgeRing;
use ddc_geom::layered::{Opening, Strip};
use ddc_geom::poly::{area, clip_convex};
use ddc_geom::{v2, Tol, V2};
use rusqlite::{params, Connection, OptionalExtension};

use crate::mass::{Bulk, ElementPart};
use crate::ops::Inv;
use crate::walls::{PastHole, WallLayer};
use crate::{Error, Model};

const EPS: f64 = 1e-9;
/// A wall this near a face stands against it, m.
const TOUCH: f64 = 1e-3;

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    if !crate::schema::has_col(db, "opening", "reveal")? {
        db.execute_batch("ALTER TABLE opening ADD COLUMN reveal TEXT")?;
    }
    // every edit asks whether any opening has a rule; partial: empty in a file without one
    db.execute_batch("CREATE INDEX IF NOT EXISTS opening_reveal ON opening(id) WHERE reveal IS NOT NULL")?;
    Ok(())
}

/// What the depth of a door or window is measured from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthFrom {
    /// The wall axis, to the middle of the frame.
    Axis,
    /// The outer face of layer n (0: the outer face of the wall; past the last layer: the inner
    /// face), to the outer face of the frame.
    Layer(usize),
}

/// Place of a door or window across its wall and the overlap of the wall in front of its frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OpeningReveal {
    /// `None`: where the component stands.
    pub from: Option<DepthFrom>,
    /// Towards the inside, m.
    pub offset: f64,
    pub laps: Laps,
}

impl OpeningReveal {
    /// `axis 0.05 0.03 0.03 0.03 0`: from, offset, overlap at the start, the end, above, below.
    pub fn text(&self) -> String {
        let from = match self.from {
            None => "-".to_string(),
            Some(DepthFrom::Axis) => "axis".to_string(),
            Some(DepthFrom::Layer(0)) => "outer".to_string(),
            Some(DepthFrom::Layer(k)) => format!("layer{k}"),
        };
        let l = self.laps;
        format!("{from} {:?} {:?} {:?} {:?} {:?}", self.offset, l.start, l.end, l.top, l.bottom)
    }

    pub fn parse(t: &str) -> Option<Self> {
        let mut w = t.split_whitespace();
        let from = match w.next()? {
            "-" => None,
            "axis" => Some(DepthFrom::Axis),
            "outer" => Some(DepthFrom::Layer(0)),
            k => Some(DepthFrom::Layer(k.strip_prefix("layer")?.parse().ok()?)),
        };
        let v: Vec<f64> = w.map(|x| x.parse().ok()).collect::<Option<_>>()?;
        let [offset, start, end, top, bottom] = v.try_into().ok()?;
        let r = OpeningReveal { from, offset, laps: Laps { start, end, top, bottom } };
        r.valid().then_some(r)
    }

    /// The same place of the frame: the offset from what this is measured from to where `p` is.
    pub fn at(mut self, p: FramePlace) -> Self {
        self.offset = match self.from {
            None => 0.0,
            Some(DepthFrom::Axis) => p.y,
            Some(DepthFrom::Layer(k)) => p.y - p.frame / 2.0 - p.edges.get(k).copied().unwrap_or(p.faces.1),
        };
        self.offset = (self.offset * 1e4).round() / 1e4;
        self
    }

    fn valid(&self) -> bool {
        let l = self.laps;
        self.offset.is_finite()
            && self.offset.abs() <= 10.0
            && [l.start, l.end, l.top, l.bottom].iter().all(|v| v.is_finite() && (0.0..=10.0).contains(v))
    }

    fn mirrored(mut self) -> Self {
        std::mem::swap(&mut self.laps.start, &mut self.laps.end);
        self
    }

    /// Offset of the frame's middle from the wall axis.
    fn middle(&self, offset0: f64, thick: &[f64], frame: f64) -> Option<f64> {
        Some(match self.from? {
            DepthFrom::Axis => self.offset,
            DepthFrom::Layer(k) => offset0 + thick.iter().take(k).sum::<f64>() + self.offset + frame / 2.0,
        })
    }
}

/// Why the wall keeps a square hole around an opening that asks for an overlap or whose wall
/// type returns its layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealRefusal {
    /// Curved, leaning or stacked wall.
    Wall,
    /// The family cuts a hole of its own shape, or states no frame depth (`FrameD`).
    Family,
    /// A corner, a wall end, a T-joint or a crossing is too near.
    Joint,
    /// The wall top or bottom or another opening is too near.
    Edge,
    /// The overlaps leave nothing open.
    Size,
}

/// The hole of one opening with a reveal row, or of any opening layers return into.
#[derive(Debug)]
pub(crate) struct WallReveal {
    pub wall: i64,
    pub opening: i64,
    /// It has a reveal row; one without is only drawn.
    pub ruled: bool,
    /// Lower left corner of the nominal opening: along the axis and above the wall base.
    pub at: (f64, f64),
    pub size: (f64, f64),
    /// Outer face of the wall from its axis.
    pub offset0: f64,
    pub cells: Result<Vec<Cell>, RevealRefusal>,
}

impl WallReveal {
    /// What each layer gains over the nominal hole; nothing where the hole stays square.
    pub fn delta(&self, n: usize) -> Vec<f64> {
        self.cells.as_ref().map_or_else(|_| vec![0.0; n], |c| delta(c, n, self.size.0, self.size.1))
    }

    fn outline(&self) -> [f64; 4] {
        let r = self.cells.as_ref().map_or([0.0, 0.0, self.size.0, self.size.1], |c| reach(c));
        [r[0] + self.at.0, r[1] + self.at.1, r[2] + self.at.0, r[3] + self.at.1]
    }

    /// Layer `k` of the wall with the hole and the returns; `solid(u0, s0, z0, u1, s1, z1)` is a box in the
    /// wall frame. `slack` lets the cut run past the layer faces.
    pub fn shape(&self, mut body: Body, k: usize, slack: f64, solid: &dyn Fn([f64; 6]) -> Body) -> Body {
        let tol = ddc_geom::Tol::default();
        let Ok(cells) = &self.cells else { return body };
        let offset0 = self.offset0;
        let boxed = |r: &[f64; 4], d0: f64, d1: f64| {
            solid([self.at.0 + r[0], offset0 + d0, self.at.1 + r[1], self.at.0 + r[2], offset0 + d1, self.at.1 + r[3]])
        };
        let own: Vec<&Cell> = cells.iter().filter(|c| c.layer == k).collect();
        for (i, c) in own.iter().enumerate() {
            let d0 = if i == 0 { c.d0 - slack } else { c.d0 };
            let d1 = if i + 1 == own.len() { c.d1 + slack } else { c.d1 };
            body = body.subtract(&boxed(&c.taken(), d0, d1), tol);
        }
        for c in cells {
            for (_, big, small) in c.rings.iter().filter(|r| r.0 == k) {
                let ring = boxed(big, c.d0, c.d1).subtract(&boxed(small, c.d0 - 0.01, c.d1 + 0.01), tol);
                body = body.union(&ring, tol);
            }
        }
        body
    }
}

/// The wall around its openings, as [`of_wall`] needs it.
pub(crate) struct Host<'a> {
    pub id: i64,
    pub wtype: i64,
    pub height: f64,
    pub offset0: f64,
    pub a: V2,
    pub dir: V2,
    /// Straight and upright.
    pub plain: bool,
    /// Its own layers, joined.
    pub layers: &'a [WallLayer],
    pub past: &'a [PastHole],
    /// Its place in the walls of `around`.
    pub at: usize,
    pub around: &'a Around<'a>,
}

/// The walls of a level as they stand joined, for what leans against the wall of a hole.
pub(crate) struct Around<'a> {
    strips: &'a [Strip],
    /// Plan rings of each wall, all layers, with their box.
    walls: Vec<(Vec<Vec<V2>>, [f64; 4])>,
    /// Top line of each wall that has one; the others end at their height.
    tops: Vec<Option<TopLine>>,
}

type TopLine = Vec<(f64, f64)>;

impl<'a> Around<'a> {
    pub fn new(strips: &'a [Strip], rings: &[Vec<Vec<BulgeRing>>], tops: Vec<Option<TopLine>>) -> Self {
        let walls = rings.iter().map(|w| {
            let r: Vec<Vec<V2>> = w.iter().flatten().map(|g| g.tessellate(ddc_geom::arc::CHORD_SAG)).collect();
            let b = bounds(r.iter().flatten());
            (r, b)
        });
        Around { strips, walls: walls.collect(), tops }
    }

    /// A wall across wall `i` touches the plan `quad` somewhere between the heights `z`. One that
    /// runs along it, such as a lining, takes nothing from the hole.
    fn meets(&self, i: usize, quad: &[V2; 4], z: (f64, f64)) -> bool {
        let (d, q) = (self.strips[i].dir(), bounds(quad.iter()));
        self.strips.iter().zip(&self.walls).enumerate().any(|(j, (s, (rings, b)))| {
            let e = s.dir();
            j != i
                && (d.x * e.y - d.y * e.x).abs() > Tol::default().angle
                && s.base < z.1 - EPS
                && b[0] <= q[2] && q[0] <= b[2] && b[1] <= q[3] && q[1] <= b[3]
                && rings.iter().any(|r| {
                    let c = clip_convex(r, quad);
                    area(&c).abs() > 1e-7 && s.base + self.top(j, &c) > z.0 + EPS
                })
        })
    }

    /// The highest point of wall `j` above its base within the plan piece `at`.
    fn top(&self, j: usize, at: &[V2]) -> f64 {
        let s = &self.strips[j];
        let Some(line) = self.tops.get(j).and_then(|t| t.as_ref()) else { return s.height };
        let (a, d) = (s.a, s.dir());
        let (u0, u1) = at.iter().map(|p| (*p - a).dot(d)).fold((f64::MAX, f64::MIN), |m, u| (m.0.min(u), m.1.max(u)));
        ends(line, u0, u1).1
    }
}

fn bounds<'p>(p: impl Iterator<Item = &'p V2>) -> [f64; 4] {
    p.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |m, v| [m[0].min(v.x), m[1].min(v.y), m[2].max(v.x), m[3].max(v.y)])
}

/// The openings of a wall without a reveal row, with their component.
fn unruled_of(db: &Connection, wall: i64) -> Result<Vec<(i64, Option<i64>)>, Error> {
    let mut st = db.prepare_cached(
        "SELECT o.id, c.id FROM opening o LEFT JOIN opening_comp l ON l.opening=o.id \
         LEFT JOIN comp c ON c.id=l.comp WHERE o.wall=?1 AND o.reveal IS NULL ORDER BY o.id",
    )?;
    let rows = st.query_map([wall], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Reveal rows of a wall, by opening.
fn rows_of(db: &Connection, wall: i64) -> Result<Vec<(i64, OpeningReveal, Option<i64>)>, Error> {
    let mut st = db.prepare_cached(
        "SELECT o.id, o.reveal, c.id FROM opening o LEFT JOIN opening_comp l ON l.opening=o.id \
         LEFT JOIN comp c ON c.id=l.comp WHERE o.wall=?1 AND o.reveal IS NOT NULL ORDER BY o.id",
    )?;
    let rows = st.query_map([wall], |r| Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?)))?;
    let mut out = vec![];
    for r in rows {
        let (id, t, comp) = r?;
        out.extend(OpeningReveal::parse(&t).map(|v| (id, v, comp)));
    }
    Ok(out)
}

/// Depth of the frame a family type states.
fn frame_depth(db: &Connection, ctype: i64) -> Result<Option<f64>, Error> {
    let (_, f, vals) = crate::components::type_of(db, ctype)?;
    Ok(f.resolve(&vals, &[]).ok().and_then(|r| r.num("FrameD")).filter(|d| *d > EPS))
}

fn wall_frame(db: &Connection, wall: i64) -> Result<(f64, Vec<f64>), Error> {
    let (off, wtype): (Option<f64>, i64) =
        db.prepare_cached("SELECT offset0, wtype FROM wall WHERE id=?1")?.query_row([wall], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let t = Model::type_thickness(db, wtype)?;
    Ok((off.unwrap_or(-t.iter().sum::<f64>() / 2.0), t))
}

/// Whether a frame with its middle at `y` has no part between the wall faces.
fn outside(y: f64, offset0: f64, thick: &[f64], frame: f64) -> bool {
    y + frame / 2.0 <= offset0 + EPS || y - frame / 2.0 >= offset0 + thick.iter().sum::<f64>() - EPS
}

/// A wall type with fewer or thinner layers may leave the frame outside: it then ends at the face.
fn kept_in(y: f64, offset0: f64, thick: &[f64], frame: f64) -> f64 {
    if !outside(y, offset0, thick, frame) {
        return y;
    }
    let total: f64 = thick.iter().sum();
    let half = frame.min(total) / 2.0;
    between(y, offset0 + half, offset0 + total - half)
}

/// `clamp` for limits that rounding may put a hair the wrong way round (a frame as deep as the wall).
fn between(y: f64, lo: f64, hi: f64) -> f64 {
    y.max(lo).min(hi)
}

/// Before a recompute: moves the components with a depth rule to where it puts them now.
pub(crate) fn place_fills(db: &Connection) -> Result<(), Error> {
    type Row = (Option<f64>, i64, String, i64, f64, i64);
    let rows: Vec<Row> = db
        .prepare_cached(
            "SELECT w.offset0, w.wtype, o.reveal, c.id, c.y, c.ctype FROM opening o JOIN opening_comp l ON l.opening=o.id \
             JOIN comp c ON c.id=l.comp JOIN wall w ON w.id=o.wall WHERE o.reveal IS NOT NULL ORDER BY o.id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
        .collect::<Result<_, _>>()?;
    let mut frames: HashMap<i64, f64> = HashMap::new();
    let mut types: HashMap<i64, Vec<f64>> = HashMap::new();
    for (off, wtype, text, comp, y, ctype) in rows {
        let Some(r) = OpeningReveal::parse(&text).filter(|r| r.from.is_some()) else { continue };
        let thick: &[f64] = match types.entry(wtype) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(Model::type_thickness(db, wtype)?),
        };
        let offset0 = off.unwrap_or(-thick.iter().sum::<f64>() / 2.0);
        let frame = match frames.get(&ctype) {
            Some(f) => *f,
            None => *frames.entry(ctype).or_insert(frame_depth(db, ctype)?.unwrap_or(0.0)),
        };
        let to = r.middle(offset0, thick, frame).map(|to| kept_in(to, offset0, thick, frame));
        if let Some(to) = to.filter(|to| (to - y).abs() > EPS) {
            db.execute("UPDATE comp SET y=?2 WHERE id=?1", params![comp, to])?;
        }
    }
    Ok(())
}

/// Components whose wall may get another hole than their rectangle: (component, wall).
pub(crate) fn cutters(db: &Connection) -> Result<Vec<(i64, i64)>, Error> {
    let rows: Vec<(i64, i64, i64, String)> = db
        .prepare_cached(
            "SELECT c.id, o.wall, w.wtype, o.reveal FROM opening o JOIN opening_comp l ON l.opening=o.id \
             JOIN comp c ON c.id=l.comp JOIN wall w ON w.id=o.wall WHERE o.reveal IS NOT NULL ORDER BY c.id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = vec![];
    let mut types: HashMap<i64, bool> = HashMap::new();
    for (comp, wall, wtype, text) in rows {
        let Some(r) = OpeningReveal::parse(&text) else { continue };
        let back = match types.get(&wtype) {
            Some(b) => *b,
            None => *types.entry(wtype).or_insert(returns(&crate::wall_edit::structure_of(db, wtype, 1.0)?)),
        };
        if !r.laps.is_zero() || back {
            out.push((comp, wall));
        }
    }
    Ok(out)
}

fn returns(s: &ddc_geom::wall_edit::Structure) -> bool {
    s.at_inserts != ddc_geom::wall_edit::Wrap::None && s.wraps.iter().any(|w| *w)
}

/// Some opening of the project has a reveal row.
pub(crate) fn any(db: &Connection) -> Result<bool, Error> {
    Ok(db.prepare_cached("SELECT EXISTS(SELECT 1 FROM opening WHERE reveal IS NOT NULL)")?.query_row([], |r| r.get(0))?)
}

/// Some wall of the level has a type whose layers return into its openings.
fn any_return(db: &Connection, level: i64) -> Result<bool, Error> {
    let sql = "SELECT EXISTS(SELECT 1 FROM wall_wrap r JOIN wall w ON w.wtype=r.wtype JOIN opening o ON o.wall=w.id \
               WHERE r.at_inserts<>'none' AND w.level=?1)";
    Ok(crate::schema::has_table(db, "wall_wrap")? && db.prepare_cached(sql)?.query_row([level], |r| r.get(0))?)
}

/// The holes of the openings of a wall that have a reveal row; `shown`: and of those without one that layers return into.
pub(crate) fn of_wall(db: &Connection, h: &Host, ops: &[(i64, Opening)], shown: bool) -> Result<Vec<WallReveal>, Error> {
    let ruled = rows_of(db, h.id)?;
    if ruled.is_empty() && !shown {
        return Ok(vec![]);
    }
    let s = crate::wall_edit::structure_of(db, h.wtype, h.height)?;
    let mut rows: Vec<(i64, Option<Laps>, Option<i64>)> = ruled.into_iter().map(|(id, r, c)| (id, Some(r.laps), c)).collect();
    if shown && returns(&s) {
        rows.extend(unruled_of(db, h.id)?.into_iter().map(|(id, c)| (id, None, c)));
    }
    let stacked = crate::wall_edit::wall_tiers(db, h.id, h.height)?.is_some();
    let mut out = vec![];
    for (id, r, comp) in rows {
        let Some((_, o)) = ops.iter().find(|o| o.0 == id) else { continue };
        let ruled = r.is_some();
        let cells = match hole(db, h, &s, stacked, r, id, comp, o)? {
            Ok(Some(c)) => solid_around(db, h, &s.thickness, o, &reach(&c))?.map_or(Ok(c), Err),
            // the nominal hole is all it asks for
            Ok(None) => Ok(vec![]),
            Err(e) => Err(e),
        };
        // an empty list would read as a hole that takes nothing
        let cells = match cells {
            Ok(c) if c.is_empty() => continue,
            Ok(c) if !ruled && c.iter().all(|c| c.rings.is_empty()) => continue,
            c => c,
        };
        out.push(WallReveal { wall: h.id, opening: id, ruled, at: (o.along, o.sill), size: (o.width, o.height), offset0: h.offset0, cells });
    }
    // one without a rule never costs another its shape: a ruled one meets only its square hole
    let boxes: Vec<(i64, bool, [f64; 4], [f64; 4])> = ops
        .iter()
        .map(|(id, o)| {
            let square = [o.along, o.sill, o.along + o.width, o.sill + o.height];
            match out.iter().find(|r| r.opening == *id) {
                Some(r) => (*id, r.ruled, square, r.outline()),
                None => (*id, true, square, square),
            }
        })
        .collect();
    for r in out.iter_mut().filter(|r| r.cells.is_ok()) {
        let b = r.outline();
        let meets = |c: &[f64; 4]| b[0] < c[2] - EPS && c[0] < b[2] - EPS && b[1] < c[3] - EPS && c[1] < b[3] - EPS;
        if boxes.iter().any(|(id, full, square, c)| *id != r.opening && meets(if *full || !r.ruled { c } else { square })) {
            r.cells = Err(RevealRefusal::Edge);
        }
    }
    Ok(out)
}

type Hole = Result<Option<Vec<Cell>>, RevealRefusal>;

/// `rule`: the laps of the opening's reveal row. Without a row it parts at its component, and without
/// one in the middle of the wall, where its fill stands.
#[allow(clippy::too_many_arguments)]
fn hole(
    db: &Connection,
    h: &Host,
    s: &ddc_geom::wall_edit::Structure,
    stacked: bool,
    rule: Option<Laps>,
    id: i64,
    comp: Option<i64>,
    o: &Opening,
) -> Result<Hole, Error> {
    let (l, ruled) = (rule.unwrap_or_default(), rule.is_some());
    if l.is_zero() && !returns(s) {
        return Ok(Ok(None));
    }
    if !h.plain || stacked {
        return Ok(Err(RevealRefusal::Wall));
    }
    let shaped: bool = db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM opening_shape WHERE opening=?1)")?
        .query_row([id], |x| x.get(0))?;
    let placed: Option<(f64, i64)> = match comp {
        Some(c) => db.prepare_cached("SELECT y, ctype FROM comp WHERE id=?1")?.query_row([c], |x| Ok((x.get(0)?, x.get(1)?))).optional()?,
        None => None,
    };
    let stated = placed.map(|(_, ctype)| frame_depth(db, ctype)).transpose()?.flatten();
    let (y, frame) = match (placed, stated) {
        _ if shaped => return Ok(Err(RevealRefusal::Family)),
        (Some((y, _)), Some(frame)) => (y, frame),
        _ if ruled => return Ok(Err(RevealRefusal::Family)),
        (Some((y, _)), None) => (y, 0.0),
        (None, _) => (h.offset0 + s.thickness.iter().sum::<f64>() / 2.0, 0.0),
    };
    let on_floor = o.sill <= EPS;
    let below = if on_floor { 0.0 } else { l.bottom };
    if l.start + l.end >= o.width - EPS || l.top + below >= o.height - EPS {
        return Ok(Err(RevealRefusal::Size));
    }
    let at = y - h.offset0;
    let hole = RevealHole { width: o.width, height: o.height, on_floor, laps: l, frame: (at - frame / 2.0, at + frame / 2.0) };
    Ok(Ok(Some(cells(s, &hole))))
}

/// Something other than whole layers of this wall within `r` (from the corner of `o`).
fn solid_around(db: &Connection, h: &Host, thick: &[f64], o: &Opening, r: &[f64; 4]) -> Result<Option<RevealRefusal>, Error> {
    let (u0, u1) = (o.along + r[0], o.along + r[2]);
    let (z0, z1) = (o.sill + r[1], o.sill + r[3]);
    let span = |ring: &[V2]| {
        ring.iter().map(|p| (*p - h.a).dot(h.dir)).fold((f64::MAX, f64::MIN), |m, u| (m.0.min(u), m.1.max(u)))
    };
    let meets = |ring: &[V2]| {
        let (a, b) = span(ring);
        a < u1 - EPS && b > u0 + EPS
    };
    let n = v2(-h.dir.y, h.dir.x);
    let at = |u: f64, s: f64| h.a + h.dir * u + n * s;
    if h.layers.len() != thick.len() || h.past.iter().any(|p| p.wall == h.id && meets(&p.ring)) {
        return Ok(Some(RevealRefusal::Joint));
    }
    // a wall that ends at the face leaves the layers whole, yet it stands across the hole
    let (out, inn) = (h.offset0 - TOUCH, h.offset0 + thick.iter().sum::<f64>() + TOUCH);
    let foot = h.around.strips[h.at].base;
    if h.around.meets(h.at, &[at(u0, out), at(u1, out), at(u1, inn), at(u0, inn)], (foot + z0, foot + z1)) {
        return Ok(Some(RevealRefusal::Joint));
    }
    let mut s0 = h.offset0;
    for (l, t) in h.layers.iter().zip(thick) {
        let strip = [at(u0, s0), at(u1, s0), at(u1, s0 + t), at(u0, s0 + t)];
        s0 += t;
        let big = l.2.iter().map(|p| area(p)).fold(0.0, |m: f64, a| if a.abs() > m.abs() { a } else { m });
        let covered: f64 = l.2.iter().filter(|p| p.len() >= 3).map(|p| area(&clip_convex(p, &strip))).sum::<f64>() * big.signum();
        if (covered - (u1 - u0) * t).abs() > 1e-7 || l.5.iter().any(|c| meets(&c.ring)) {
            return Ok(Some(RevealRefusal::Joint));
        }
    }
    let lines: (Option<String>, Option<String>) =
        db.prepare_cached("SELECT top_profile, top_core FROM wall WHERE id=?1")?.query_row([h.id], |x| Ok((x.get(0)?, x.get(1)?)))?;
    let tops = [lines.0, lines.1].into_iter().flatten().filter_map(|t| crate::walls::parse_top_profile(&t));
    let mut shapes = crate::cuts::Shapes::default();
    let foot = crate::cuts::base_profile(db, &mut shapes, h.id)?.map_or(0.0, |b| ends(&b, u0, u1).1);
    let head = tops.map(|t| ends(&t, u0, u1).0).fold(f64::MAX, f64::min);
    let head = if head == f64::MAX { h.height } else { head };
    Ok((z1 > head + EPS || z0 < foot.max(0.0) - EPS).then_some(RevealRefusal::Edge))
}

/// Lowest and highest point of a line between `u0` and `u1`; it runs level past its ends.
fn ends(line: &[(f64, f64)], u0: f64, u1: f64) -> (f64, f64) {
    let (Some(first), Some(last)) = (line.first(), line.last()) else { return (f64::MAX, f64::MIN) };
    let mut m = (f64::MAX, f64::MIN);
    let mut take = |z: f64| m = (m.0.min(z), m.1.max(z));
    if u0 < first.0 {
        take(first.1);
    }
    if u1 > last.0 {
        take(last.1);
    }
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (lo, hi) = (a.0.max(u0), b.0.min(u1));
        if lo > hi {
            continue;
        }
        for u in [lo, hi] {
            let k = if b.0 - a.0 > EPS { (u - a.0) / (b.0 - a.0) } else { 0.0 };
            take(a.1 + (b.1 - a.1) * k);
        }
        if b.0 - a.0 <= EPS {
            take(b.1);
        }
    }
    m
}

/// Swaps the overlaps of the two jambs: the wall direction or the opening was reversed.
/// `cond` is a condition on `opening` with one parameter.
pub(crate) fn mirror_laps(db: &Connection, cond: &str, arg: i64) -> Result<(), Error> {
    let rows: Vec<(i64, String)> = db
        .prepare(&format!("SELECT id, reveal FROM opening WHERE {cond} AND reveal IS NOT NULL"))?
        .query_map([arg], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (id, t) in rows {
        if let Some(r) = OpeningReveal::parse(&t) {
            db.execute("UPDATE opening SET reveal=?2 WHERE id=?1", params![id, r.mirrored().text()])?;
        }
    }
    Ok(())
}

/// Place of the frame across the wall, offsets from the axis.
#[derive(Clone, Debug, PartialEq)]
pub struct FramePlace {
    /// Middle of the frame.
    pub y: f64,
    pub frame: f64,
    /// Outer and inner face of the wall.
    pub faces: (f64, f64),
    /// Outer face of each layer.
    pub edges: Vec<f64>,
}

impl Model {
    /// Depth rule and overlaps of an opening; `None` for one that has none of its own.
    pub fn opening_reveal(&self, id: i64) -> Result<Option<OpeningReveal>, Error> {
        let t: Option<Option<String>> =
            self.db.query_row("SELECT reveal FROM opening WHERE id=?1", [id], |r| r.get(0)).optional()?;
        match t {
            None => Err(Error::Invalid(format!("no such opening {id}"))),
            Some(t) => Ok(t.as_deref().and_then(OpeningReveal::parse)),
        }
    }

    /// Sets the depth rule and the overlaps of a door or window; `None` puts it back on the axis
    /// with its square hole. A plain one gets its component in the same operation.
    pub fn set_opening_reveal(&mut self, id: i64, r: Option<&OpeningReveal>) -> Result<(), Error> {
        let bad = |m: String| Err(Error::Invalid(m));
        let row: Option<(i64, String, f64, f64)> = self
            .db
            .query_row("SELECT wall, kind, width, height FROM opening WHERE id=?1", [id], |x| {
                Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?))
            })
            .optional()?;
        let Some((wall, kind, width, height)) = row else { return bad(format!("no such opening {id}")) };
        if kind != "door" && kind != "window" {
            return bad(format!("opening {id} is a {kind}: only a door or window has a place in the wall"));
        }
        if let Some(r) = r {
            if !r.valid() {
                return bad("offset and overlaps must be lengths up to 10 m, overlaps not below 0".into());
            }
            let l = r.laps;
            if l.start + l.end >= width - EPS || l.top + l.bottom >= height - EPS {
                return bad(format!("the overlaps leave nothing open in opening {id}"));
            }
        }
        if r.is_none() && self.opening_reveal(id)?.is_none() {
            return Ok(());
        }
        self.op("wall_opening_reveal", |db| {
            let (comp, made) = crate::opening_comp::fill_of_opening(db, id)?;
            let ctype: i64 = db.query_row("SELECT ctype FROM comp WHERE id=?1", [comp], |x| x.get(0))?;
            if let Some(r) = r {
                let (offset0, thick) = wall_frame(db, wall)?;
                let frame = frame_depth(db, ctype)?.unwrap_or(0.0);
                if r.middle(offset0, &thick, frame).is_some_and(|y| outside(y, offset0, &thick, frame)) {
                    return Err(Error::Invalid(format!("opening {id} would stand outside wall {wall}")));
                }
            }
            let inv = Inv::default().restore(db, "opening", "id", id)?.restore(db, "comp", "id", comp)?;
            db.execute("UPDATE opening SET reveal=?2 WHERE id=?1", params![id, r.map(OpeningReveal::text)])?;
            if r.is_none() {
                db.execute("UPDATE comp SET y=0 WHERE id=?1", [comp])?;
            }
            Ok(((), id, inv.then(made)))
        })
    }

    /// Where the frame of a door or window stands; `None` for a plain opening.
    pub fn opening_frame_place(&self, id: i64) -> Result<Option<FramePlace>, Error> {
        let row: Option<(i64, f64, i64)> = self
            .db
            .query_row(
                "SELECT o.wall, c.y, c.ctype FROM opening o JOIN opening_comp l ON l.opening=o.id \
                 JOIN comp c ON c.id=l.comp WHERE o.id=?1",
                [id],
                |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)),
            )
            .optional()?;
        let Some((wall, y, ctype)) = row else { return Ok(None) };
        let (offset0, thick) = wall_frame(&self.db, wall)?;
        let frame = frame_depth(&self.db, ctype)?.unwrap_or(0.0);
        let mut edges = vec![];
        let mut s = offset0;
        for t in &thick {
            edges.push(s);
            s += t;
        }
        Ok(Some(FramePlace { y, frame, faces: (offset0, s), edges }))
    }

    /// The reveal of the opening with its frame's middle moved to `y` from the axis, and the place
    /// it gets: kept between the wall faces, to 0.1 mm; what the depth is measured from stays (the axis when nothing was set).
    pub fn opening_reveal_at(&self, id: i64, y: f64) -> Result<(OpeningReveal, f64), Error> {
        let (wall, plain) = self.db.query_row(
            "SELECT wall, along, width, sill, height, kind FROM opening WHERE id=?1",
            [id],
            |x| {
                let o = crate::OpeningSpec { along: x.get(1)?, width: x.get(2)?, sill: x.get(3)?, height: x.get(4)?, kind: x.get(5)? };
                Ok((x.get::<_, i64>(0)?, o))
            },
        )?;
        let (offset0, thick) = wall_frame(&self.db, wall)?;
        let total: f64 = thick.iter().sum();
        // a plain one gets its frame together with its first depth
        let frame = match self.opening_frame_place(id)? {
            Some(p) => p.frame,
            None => crate::opening_comp::plain_frame(&self.db, &plain)?.unwrap_or(0.0),
        };
        let half = (frame / 2.0).min(total / 2.0);
        let y = between(y, offset0 + half, offset0 + total - half);
        let mut r = self.opening_reveal(id)?.unwrap_or_default();
        let from = r.from.unwrap_or(DepthFrom::Axis);
        r = OpeningReveal { from: Some(from), offset: 0.0, laps: r.laps };
        let zero = r.middle(offset0, &thick, frame).unwrap_or(0.0);
        r.offset = ((y - zero) * 1e4).round() / 1e4;
        Ok((r, zero + r.offset))
    }

    /// Why the wall has a square hole around this opening although its reveal asks for more.
    pub fn opening_reveal_refusal(&self, id: i64) -> Result<Option<RevealRefusal>, Error> {
        let row: Option<(i64, f64)> = self
            .db
            .query_row(
                "SELECT w.level, l.elevation FROM opening o JOIN wall w ON w.id=o.wall JOIN level l ON l.id=w.level \
                 WHERE o.id=?1 AND o.reveal IS NOT NULL",
                [id],
                |x| Ok((x.get(0)?, x.get(1)?)),
            )
            .optional()?;
        let Some((level, elevation)) = row else { return Ok(None) };
        let lw = crate::walls::level_walls(&self.db, level, elevation)?;
        Ok(lw.reveals.iter().find(|r| r.opening == id).and_then(|r| r.cells.as_ref().err().copied()))
    }

    /// Middle of the frame of each door and window of a level that has one, across the wall from its axis.
    pub fn level_frame_lines(&self, level: i64) -> Result<HashMap<i64, f64>, Error> {
        let sql = "SELECT l.opening, c.y FROM opening o JOIN wall w ON w.id=o.wall JOIN opening_comp l ON l.opening=o.id \
                   JOIN comp c ON c.id=l.comp WHERE w.level=?1";
        let mut st = self.db.prepare_cached(sql)?;
        let rows = st.query_map([level], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Openings of a level that layers of the wall return into: on the outer, on the inner side of the frame.
    pub fn level_returns(&self, level: i64) -> Result<HashMap<i64, [bool; 2]>, Error> {
        if !any_return(&self.db, level)? {
            return Ok(HashMap::new());
        }
        let elevation: f64 = self.db.query_row("SELECT elevation FROM level WHERE id=?1", [level], |x| x.get(0))?;
        let lw = crate::walls::level_walls_as(&self.db, level, elevation, true)?;
        let back = |c: &[Cell]| {
            let ring = |f: fn(usize, usize) -> bool| c.iter().any(|c| c.rings.iter().any(|r| f(r.0, c.layer)));
            [ring(|r, layer| r < layer), ring(|r, layer| r > layer)]
        };
        let all = lw.reveals.iter().filter_map(|r| Some((r.opening, back(r.cells.as_ref().ok()?))));
        Ok(all.filter(|b| b.1 != [false; 2]).collect())
    }

    /// Walls of a level whose layers go another way around a door or window than its rectangle.
    pub fn walls_with_reveal(&self, level: i64) -> Result<Vec<i64>, Error> {
        if !any(&self.db)? {
            return Ok(vec![]);
        }
        let elevation: f64 = self.db.query_row("SELECT elevation FROM level WHERE id=?1", [level], |x| x.get(0))?;
        let lw = crate::walls::level_walls(&self.db, level, elevation)?;
        let mut v: Vec<i64> = lw.reveals.iter().filter(|r| r.cells.is_ok()).map(|r| r.wall).collect();
        v.dedup();
        Ok(v)
    }

    /// The bodies to draw: `joined_parts` of [`Self::walls_with_reveal`], and the walls whose layers
    /// return around an opening without a depth rule. The joins of the level are worked out once.
    /// `kept(wall, key, build)` gives the body it has for an equal key or takes a new one from `build`.
    pub fn reveal_wall_parts<T>(
        &self,
        level: i64,
        kept: &mut dyn FnMut(i64, String, &mut dyn FnMut() -> RevealParts) -> T,
    ) -> Result<HashMap<i64, T>, Error> {
        let mut out = HashMap::new();
        let back = any_return(&self.db, level)?;
        if !back && !any(&self.db)? {
            return Ok(out);
        }
        let mut bulk = if back { Bulk::shown() } else { Bulk::many() };
        let elevated = bulk.level_walls(&self.db, level)?;
        let mut walls: Vec<i64> = elevated.reveals.iter().filter(|r| r.cells.is_ok()).map(|r| r.wall).collect();
        walls.dedup();
        for w in walls {
            let key = crate::mass::revealed_key(&self.db, level, w, &mut bulk)?;
            let mut build = || self.joined_parts_with("wall", w, &mut bulk).map_err(|e| e.to_string());
            out.insert(w, kept(w, key, &mut build));
        }
        Ok(out)
    }

    /// The open space of the openings of `wall` whose hole is not one box: (opening, boxes from
    /// outside inwards), a box as `[u0, s0, z0, u1, s1, z1]`: along the axis, across from it and
    /// above the wall base.
    pub fn opening_reveal_boxes(&self, wall: i64) -> Result<Vec<(i64, RevealBoxes)>, Error> {
        let level: i64 = self.db.query_row("SELECT level FROM wall WHERE id=?1", [wall], |x| x.get(0))?;
        let all = self.level_reveal_boxes(level)?;
        Ok(all.into_iter().filter(|b| b.0 == wall).map(|b| (b.1, b.2)).collect())
    }

    /// [`Self::opening_reveal_boxes`] of every wall of a level: (wall, opening, boxes).
    pub fn level_reveal_boxes(&self, level: i64) -> Result<Vec<(i64, i64, RevealBoxes)>, Error> {
        if !any(&self.db)? {
            return Ok(vec![]);
        }
        let elevation: f64 = self.db.query_row("SELECT elevation FROM level WHERE id=?1", [level], |x| x.get(0))?;
        let lw = crate::walls::level_walls(&self.db, level, elevation)?;
        let mut out = vec![];
        for r in &lw.reveals {
            let Ok(cells) = &r.cells else { continue };
            let mut boxes: RevealBoxes = vec![];
            for c in cells {
                let h = c.hole;
                let b = [r.at.0 + h[0], r.offset0 + c.d0, r.at.1 + h[1], r.at.0 + h[2], r.offset0 + c.d1, r.at.1 + h[3]];
                match boxes.last_mut().filter(|p| [0, 2, 3, 5].iter().all(|&k| (p[k] - b[k]).abs() < EPS)) {
                    Some(p) => p[4] = b[4],
                    None => boxes.push(b),
                }
            }
            if boxes.len() > 1 {
                out.push((r.wall, r.opening, boxes));
            }
        }
        Ok(out)
    }
}

/// Layers of a wall with its holes, or why they cannot be built.
pub type RevealParts = Result<Vec<ElementPart>, String>;

/// Boxes `[u0, s0, z0, u1, s1, z1]` in the frame of a wall.
pub type RevealBoxes = Vec<[f64; 6]>;

#[cfg(test)]
#[path = "opening_reveal_tests.rs"]
mod tests;
