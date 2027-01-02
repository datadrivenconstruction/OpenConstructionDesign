// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! MEP networks (schema 16): systems `mep_system` (type, color) and runs `mep_run` (network kind,
//! section, material and DN, wall, insulation, lining, elbow radius, slope, axis points in
//! world coordinates, end caps). A system's network is computed on the fly: nodes are coinciding
//! ends, a run end at the middle of another (tee), and component connections; fittings follow
//! from the branch count and sections: elbow, tee, cross, transition, cap.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ddc_geom::math::{v2, v3, V2, V3};
use ddc_geom::mep::clash::{self, Aabb, Body, Convex};
use ddc_geom::mep::{
    self, Detail, Domain, FittingKind, Frame, Piece, PipeMaterial, PlanPrim, Plane, Qty, Section, Shape,
    SystemKind,
};
use ddc_geom::mesh::Mesh;
use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, Model};

/// End coincidence tolerance, m.
const TOL: f64 = 1e-3;
/// Component connection: tolerance to the connection point, m.
const PORT_TOL: f64 = 5e-3;

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

fn p3(p: V3) -> (f64, f64, f64) {
    (p.x, p.y, p.z)
}

/// Property of a run whose listed ends ("start", "end") meet others with no fitting between them;
/// present on every run of such a joint, empty where only another run ends on its side.
pub const OPEN_JOINT: &str = "DDC_Mep.OpenJoint";

/// Words of [`OPEN_JOINT`] beside "start" and "end": `port0:<pair>` at the start and `port1:<pair>`
/// at the end of the run; the two ends an imported file connects carry the same `<pair>`.
const OPEN_LINKED: [&str; 2] = ["port0:", "port1:"];

/// The end (0 start, 1 end) and the pair that `word` of [`OPEN_JOINT`] names.
fn open_link(word: &str) -> Option<(u8, &str)> {
    (0u8..2).find_map(|end| Some((end, word.strip_prefix(OPEN_LINKED[usize::from(end)])?)))
}

/// Connections the words of [`OPEN_JOINT`] state: the end of the run and the pair it is in.
pub fn open_links(words: &str) -> impl Iterator<Item = (u8, &str)> {
    words.split(',').filter_map(open_link)
}

/// `words` with exactly these connections.
pub fn with_open_links(words: &str, links: &[(u8, String)]) -> String {
    let kept = words.split(',').filter(|w| !w.is_empty() && open_link(w).is_none()).map(str::to_string);
    let stated = links.iter().map(|(end, pair)| format!("{}{pair}", OPEN_LINKED[usize::from(*end)]));
    kept.chain(stated).collect::<Vec<_>>().join(",")
}

/// `words` of a run whose end `gone` went to another run.
pub(crate) fn without_open_end(words: &str, gone: u8) -> String {
    let name = ["start", "end"][usize::from(gone)];
    let stays = |w: &&str| !w.is_empty() && *w != name && open_link(w).is_none_or(|l| l.0 != gone);
    words.split(',').filter(stays).collect::<Vec<_>>().join(",")
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunSpec {
    pub system: i64,
    pub level: i64,
    pub section: Section,
    pub material: Option<PipeMaterial>,
    pub dn: Option<u32>,
    /// Elbow radius along the axis; None means by material/network-kind rule.
    pub bend: Option<f64>,
    /// Turn of the section about the axis, rad, from lying flat on the first level straight. None:
    /// a run stored before the turn was, which keeps the place it had.
    pub roll: Option<f64>,
    /// Slope, % downward from the first point (drainage); applied to the points on write.
    pub slope: f64,
    /// Axis points, world coordinates (z is the absolute elevation).
    pub points: Vec<(f64, f64, f64)>,
    /// Caps at the start and end.
    pub caps: (bool, bool),
}

impl RunSpec {
    pub fn new(system: i64, level: i64, section: Section, points: Vec<(f64, f64, f64)>) -> Self {
        RunSpec {
            system,
            level,
            section,
            material: None,
            dn: None,
            bend: None,
            roll: Some(0.0),
            slope: 0.0,
            points,
            caps: (false, false),
        }
    }
    /// Pipe from the material catalog: outer diameter and wall by DN.
    pub fn pipe(
        system: i64,
        level: i64,
        material: PipeMaterial,
        dn: u32,
        points: Vec<(f64, f64, f64)>,
    ) -> Result<Self, Error> {
        let s = material
            .by_dn(dn)
            .ok_or_else(|| Error::Invalid(format!("no DN{dn} in {} catalog", material.name())))?;
        let mut sec = Section::new(Domain::Pipe, Shape::Round { d: s.od });
        sec.wall = s.wall;
        let mut r = RunSpec::new(system, level, sec, points);
        r.material = Some(material);
        r.dn = Some(dn);
        Ok(r)
    }
    /// The points of the run as built, its slope applied.
    pub fn pts(&self) -> Vec<V3> {
        let p: Vec<V3> = self.points.iter().map(|&(x, y, z)| v3(x, y, z)).collect();
        if self.slope != 0.0 {
            mep::apply_slope(&p, self.slope)
        } else {
            p
        }
    }
    /// Moves every point in plan by `p`, of matrix `m` (a turn, a mirror or a uniform scale),
    /// the section with it.
    pub fn map_plan(&mut self, m: [[f64; 2]; 2], p: impl Fn((f64, f64)) -> (f64, f64)) {
        let was = self.pts();
        for q in &mut self.points {
            let r = p((q.0, q.1));
            *q = (r.0, r.1, q.2);
        }
        self.roll = self.roll.map(|r| mep::moved_roll(&was, r, &self.pts(), m));
    }
    /// Elbow radius on the axis: the run's own, its catalogue pipe's, else the section default.
    pub fn radius(&self, normal_along_up: bool) -> f64 {
        if let Some(r) = self.bend {
            return r;
        }
        if let (Some(m), Some(dn)) = (self.material, self.dn) {
            if let Some(s) = m.by_dn(dn) {
                return m.bend_radius(&s);
            }
        }
        mep::default_bend_radius(&self.section, normal_along_up)
    }
    /// Drops the corner of any leg too short for its elbows (see `mep::fit_bends`); a run
    /// whose elbows fit keeps its points exactly.
    pub fn fit_bends(&mut self) {
        let mut p: Vec<V3> = self.points.iter().map(|&(x, y, z)| v3(x, y, z)).collect();
        let n = p.len();
        mep::fit_bends(&mut p, &|u| self.radius(u), (0.0, 0.0), self.roll);
        if p.len() != n {
            self.points = p.into_iter().map(p3).collect();
        }
    }
    /// The run as a planned network writes it: its elbows fitted, its slope in the points.
    pub fn stored(&self) -> RunSpec {
        let mut s = self.clone();
        s.fit_bends();
        s.points = s.pts().into_iter().map(p3).collect();
        s
    }
    /// Shortest segment that fits an elbow, m.
    pub fn min_leg(&self) -> f64 {
        2.5 * self.radius(false)
    }
    /// Size label: DN100, Ø200, 400x200, 400x200 oval.
    pub fn size_label(&self) -> String {
        size_label(&self.section, self.dn)
    }
}

fn size_label(s: &Section, dn: Option<u32>) -> String {
    let mm = |v: f64| format!("{}", (v * 1000.0 * 10.0).round() / 10.0);
    if let Some(dn) = dn {
        return format!("DN{dn}");
    }
    match s.shape {
        Shape::Round { d } => format!("Ø{}", mm(d)),
        Shape::Rect { w, h } => format!("{}x{}", mm(w), mm(h)),
        Shape::Oval { w, h } => format!("{}x{} oval", mm(w), mm(h)),
    }
}

fn shape_cols(s: Shape) -> (&'static str, f64, f64) {
    match s {
        Shape::Round { d } => ("round", d, d),
        Shape::Rect { w, h } => ("rect", w, h),
        Shape::Oval { w, h } => ("oval", w, h),
    }
}

fn shape_of(k: &str, w: f64, h: f64) -> Result<Shape, Error> {
    Ok(match k {
        "round" => Shape::Round { d: w },
        "rect" => Shape::Rect { w, h },
        "oval" => Shape::Oval { w, h },
        o => return invalid(format!("unknown section shape {o}")),
    })
}

/// Axis points as text: "x y z;x y z" (exact decimal representation).
pub fn points_text(p: &[(f64, f64, f64)]) -> String {
    p.iter()
        .map(|(x, y, z)| format!("{x:?} {y:?} {z:?}"))
        .collect::<Vec<_>>()
        .join(";")
}

pub fn parse_points(s: &str) -> Option<Vec<(f64, f64, f64)>> {
    s.split(';')
        .map(|t| {
            let v: Vec<f64> = t
                .split_whitespace()
                .map(|x| x.parse().ok())
                .collect::<Option<_>>()?;
            match v[..] {
                [x, y, z] if v.iter().all(|a| a.is_finite()) => Some((x, y, z)),
                _ => None,
            }
        })
        .collect()
}

/// A network system.
#[derive(Clone, Debug, PartialEq)]
pub struct MepSystem {
    pub id: i64,
    pub name: String,
    pub kind: SystemKind,
    pub color: [u8; 3],
}

/// A network fitting with quantities.
#[derive(Clone, Debug, PartialEq)]
pub struct Fitting {
    pub kind: FittingKind,
    pub at: (f64, f64, f64),
    pub runs: Vec<i64>,
    pub size: String,
    pub qty: Qty,
}

/// A network graph node.
#[derive(Clone, Debug, PartialEq)]
pub struct MepNode {
    pub at: (f64, f64, f64),
    /// Branches: (run, end 0/1 or tap point 2).
    pub arms: Vec<(i64, u8)>,
    /// Connected component and connection name.
    pub port: Option<(i64, String)>,
    pub fitting: Option<FittingKind>,
}

/// Network graph: nodes, edges (a run between nodes), fittings, open ends.
#[derive(Clone, Debug, Default)]
pub struct MepNetwork {
    pub nodes: Vec<MepNode>,
    /// (run, start node, end node).
    pub edges: Vec<(i64, usize, usize)>,
    pub fittings: Vec<Fitting>,
    /// Ends with no connection and no cap: (run, point).
    pub open_ends: Vec<(i64, (f64, f64, f64))>,
    /// Route pieces (straights and elbows) with section: for bodies, plan, intersections.
    pub pieces: Vec<(i64, Piece, Section)>,
    /// Fitting bodies: (index in `fittings`, mesh).
    pub fitting_meshes: Vec<(usize, Mesh)>,
    /// Straight parts of tees/crosses and caps, for intersections and plan.
    pub fitting_pieces: Vec<(i64, Piece, Section)>,
    /// Bodies between two sizes, for plan and section.
    pub tapers: Vec<Taper>,
}

/// A transition: section `ends[0]` at its point becomes `ends[1]` at the other.
#[derive(Clone, Copy, Debug)]
pub struct Taper {
    pub run: i64,
    pub ends: [(Section, V3); 2],
    pub frame: Frame,
}

impl Taper {
    /// The ends by one outline of their sections (outer, inner, envelope).
    pub fn by(&self, f: impl Fn(&Section) -> Shape) -> [(Shape, V3); 2] {
        self.ends.map(|(s, p)| (f(&s), p))
    }
}

impl MepNetwork {
    /// Number of connected components of the graph.
    pub fn parts(&self) -> usize {
        self.parts_with(&[])
    }
    /// Connected parts when the node pairs `extra` are joined too (units inline on a run).
    pub fn parts_with(&self, extra: &[(usize, usize)]) -> usize {
        let mut up: Vec<usize> = (0..self.nodes.len()).collect();
        fn find(u: &mut [usize], x: usize) -> usize {
            let mut r = x;
            while u[r] != r {
                r = u[r];
            }
            u[x] = r;
            r
        }
        for (a, b) in self.edges.iter().map(|e| (e.1, e.2)).chain(extra.iter().copied()) {
            let (ra, rb) = (find(&mut up, a), find(&mut up, b));
            up[ra] = rb;
        }
        (0..self.nodes.len())
            .filter(|&i| find(&mut up, i) == i)
            .count()
    }
    pub fn count(&self, k: FittingKind) -> usize {
        self.fittings.iter().filter(|f| f.kind == k).count()
    }
}

/// Quantity row by size.
#[derive(Clone, Debug, PartialEq)]
pub struct SizeRow {
    pub system: i64,
    pub domain: Domain,
    pub material: Option<PipeMaterial>,
    pub size: String,
    /// Length of straight runs (excluding fittings), m.
    pub length: f64,
    pub surface: f64,
    pub volume: f64,
    pub insulation: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MepQty {
    pub sizes: Vec<SizeRow>,
    /// (fitting kind, size, count).
    pub fittings: Vec<(&'static str, String, usize)>,
    /// Everything together: straights and fittings.
    pub total: Qty,
}

/// Intersection of a network run with a structure.
#[derive(Clone, Debug, PartialEq)]
pub struct MepClash {
    pub run: i64,
    /// wall | slab | column | beam
    pub other: &'static str,
    pub other_id: i64,
    pub volume: f64,
}

/// Network plan primitive.
#[derive(Clone, Debug, PartialEq)]
pub struct MepPlanPrim {
    pub run: i64,
    pub color: [u8; 3],
    pub prim: PlanPrim,
}

/// Every component connection of the model, ordered by component.
#[derive(Default)]
pub(crate) struct Ports {
    pub all: Vec<WorldPort>,
    /// Component: its part of `all`.
    of: HashMap<i64, std::ops::Range<usize>>,
}

impl Ports {
    pub fn of(&self, comp: i64) -> &[WorldPort] {
        self.of.get(&comp).map_or(&[][..], |r| &self.all[r.clone()])
    }
}

/// The connections and the whole network of one model state: every plan and section of a drawing
/// set reads them.
#[derive(Default)]
pub(crate) struct NetCache(Mutex<Option<NetAt>>);

struct NetAt {
    key: NetKey,
    ports: Option<Arc<Ports>>,
    net: Option<Arc<MepNetwork>>,
    groups: Option<Arc<grouping::Groups>>,
}

type NetKey = (u64, i64);

/// Component connection in world coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldPort {
    pub comp: i64,
    pub name: String,
    pub domain: Domain,
    pub system: Option<SystemKind>,
    /// Way of the medium, seen from the device; None: the family does not say.
    pub side: Option<ddc_geom::component::PortSide>,
    pub at: (f64, f64, f64),
    pub dir: (f64, f64, f64),
    /// Diameter, or the width of a rectangular connector.
    pub size: f64,
    /// Height of a rectangular connector; None: round.
    pub height: Option<f64>,
}

/// Shortest segment a run keeps; closer consecutive points are one point. Equal to the node
/// snapping `TOL`, so no segment is kept that the network would join into one node.
const MIN_SEGMENT: f64 = TOL;

/// Run with repeated consecutive points dropped; refused when a point is not finite or fewer
/// than two distinct points remain.
fn dedup_points(s: &RunSpec) -> Result<RunSpec, Error> {
    if s.points.iter().any(|p| !(p.0.is_finite() && p.1.is_finite() && p.2.is_finite())) {
        return invalid("run point is not a finite number");
    }
    let mut out = s.clone();
    out.points.clear();
    for p in &s.points {
        let same = out.points.last().is_some_and(|q| {
            ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2) + (p.2 - q.2).powi(2)).sqrt() < MIN_SEGMENT
        });
        if !same {
            out.points.push(*p);
        }
    }
    if out.points.len() < 2 {
        return invalid("run has no length: all its points coincide");
    }
    Ok(out)
}

fn check_spec(db: &Connection, s: &RunSpec) -> Result<(), Error> {
    check_edit(db, s, None)
}

/// The same for run `cur` edited into `s`.
fn check_edit(db: &Connection, s: &RunSpec, cur: Option<&RunSpec>) -> Result<(), Error> {
    let kind: Option<String> = db
        .query_row("SELECT kind FROM mep_system WHERE id=?1", [s.system], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(kind) = kind else {
        return invalid(format!("no such system {}", s.system));
    };
    // a run that keeps its system and domain is not refused for what the file says of them
    let kept = cur.is_some_and(|c| c.system == s.system && c.section.domain == s.section.domain);
    match SystemKind::parse(&kind) {
        _ if kept => {}
        Some(k) if k.domains().contains(&s.section.domain) => {}
        Some(k) => return invalid(format!("{} system cannot carry {}", k.name(), s.section.domain.name())),
        None => {
            let known: Vec<&str> = SystemKind::ALL.iter().map(|k| k.name()).collect();
            return invalid(format!(
                "bad system kind '{kind}' of system {}: choose another system; the kinds are {}",
                s.system,
                known.join(", ")
            ));
        }
    }
    if db.query_row("SELECT count(*) FROM level WHERE id=?1", [s.level], |r| {
        r.get::<_, i64>(0)
    })? == 0
    {
        return invalid(format!("no level {}", s.level));
    }
    let sec = &s.section;
    if !sec.shape.valid()
        || ![sec.wall, sec.insulation, sec.lining, s.slope]
            .iter()
            .all(|v| v.is_finite() && *v >= 0.0)
        || !sec.inner().valid()
        || s.bend.is_some_and(|b| !(b.is_finite() && b > 0.0))
        || s.roll.is_some_and(|r| !r.is_finite())
    {
        return invalid("bad section, thickness, bend, rotation or slope");
    }
    mep::route_rolled(&s.pts(), &|u| s.radius(u), (0.0, 0.0), s.roll)
        .map_err(|e| Error::Geom(format!("run: {e}")))?;
    Ok(())
}

/// An edge of a network between its node fittings. A leg too short for the elbows and the
/// fittings at its ends gives its corner to the next leg; a straight still too short for the
/// fittings at both ends lets them share it, so a short piece between fittings never fails.
fn route_fitted(
    pts: &[V3],
    radius: &dyn Fn(bool) -> f64,
    trim: (f64, f64),
    roll: Option<f64>,
) -> Result<Vec<Piece>, mep::RouteError> {
    match mep::route_rolled(pts, radius, trim, roll) {
        Err(mep::RouteError::TooShort { .. }) => {}
        r => return r,
    }
    let mut p = pts.to_vec();
    mep::fit_bends(&mut p, radius, trim, roll);
    match mep::route_rolled(&p, radius, trim, roll) {
        Err(mep::RouteError::TooShort { .. }) if p.len() == 2 => {}
        r => return r,
    }
    let len = (p[1] - p[0]).len();
    let k = len / (trim.0 + trim.1).max(1e-12) * (1.0 - 1e-9);
    mep::route_rolled(&p, radius, (trim.0 * k, trim.1 * k), roll)
}

fn write_run(db: &Connection, s: &RunSpec, id: Option<i64>) -> Result<i64, Error> {
    let (k, w, h) = shape_cols(s.section.shape);
    let pts: Vec<(f64, f64, f64)> = s.pts().into_iter().map(p3).collect();
    db.prepare_cached(
        "INSERT OR REPLACE INTO mep_run(id,system,level,domain,shape,w,h,wall,insulation,lining,\
         material,dn,bend,slope,points,cap0,cap1,roll) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
    )?
    .execute(params![
        id,
        s.system,
        s.level,
        s.section.domain.name(),
        k,
        w,
        h,
        s.section.wall,
        s.section.insulation,
        s.section.lining,
        s.material.map(|m| m.name()),
        s.dn,
        s.bend,
        s.slope,
        points_text(&pts),
        s.caps.0 as i64,
        s.caps.1 as i64,
        s.roll
    ])?;
    Ok(db.last_insert_rowid())
}

/// Writes a standing run over in place: unlike a replacing insert it drops nothing that refers
/// to the row.
fn update_run(db: &Connection, s: &RunSpec, id: i64) -> Result<(), Error> {
    let (k, w, h) = shape_cols(s.section.shape);
    let pts: Vec<(f64, f64, f64)> = s.pts().into_iter().map(p3).collect();
    db.prepare_cached(
        "UPDATE mep_run SET system=?2,level=?3,domain=?4,shape=?5,w=?6,h=?7,wall=?8,\
         insulation=?9,lining=?10,material=?11,dn=?12,bend=?13,slope=?14,points=?15,cap0=?16,\
         cap1=?17,roll=?18 WHERE id=?1",
    )?
    .execute(params![
        id,
        s.system,
        s.level,
        s.section.domain.name(),
        k,
        w,
        h,
        s.section.wall,
        s.section.insulation,
        s.section.lining,
        s.material.map(|m| m.name()),
        s.dn,
        s.bend,
        s.slope,
        points_text(&pts),
        s.caps.0 as i64,
        s.caps.1 as i64,
        s.roll
    ])?;
    Ok(())
}

/// Writes a run without journaling (for importers inside their own operation).
pub fn insert_mep_run(db: &Connection, s: &RunSpec) -> Result<i64, Error> {
    write_run(db, s, None)
}

/// Rewrites run `id` in place without journaling (re-import; the row is not deleted).
pub fn replace_mep_run(db: &Connection, id: i64, s: &RunSpec) -> Result<(), Error> {
    write_run(db, s, Some(id)).map(|_| ())
}

#[cfg(test)]
thread_local! {
    /// Runs read on this thread (work-count tests).
    pub(crate) static RUN_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(crate) fn read_run(db: &Connection, id: i64) -> Result<RunSpec, Error> {
    #[cfg(test)]
    RUN_READS.with(|c| c.set(c.get() + 1));
    let row = db
        .prepare_cached(
            "SELECT system,level,domain,shape,w,h,wall,insulation,lining,material,dn,bend,slope,\
             points,cap0,cap1,roll FROM mep_run WHERE id=?1",
        )?
        .query_row(
            [id],
            |r| {
                Ok((
                    (r.get::<_, i64>(0)?, r.get::<_, i64>(1)?),
                    (r.get::<_, String>(2)?, r.get::<_, String>(3)?),
                    [
                        r.get::<_, f64>(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                    ],
                    (
                        r.get::<_, Option<String>>(9)?,
                        r.get::<_, Option<u32>>(10)?,
                        r.get::<_, Option<f64>>(11)?,
                        r.get::<_, f64>(12)?,
                    ),
                    r.get::<_, String>(13)?,
                    (r.get::<_, i64>(14)?, r.get::<_, i64>(15)?, r.get::<_, Option<f64>>(16)?),
                ))
            },
        )
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no such run {id}")))?;
    let ((system, level), (dom, shape), [w, h, wall, ins, lin], (mat, dn, bend, slope), pts, caps) =
        row;
    let domain = Domain::parse(&dom).ok_or_else(|| Error::Invalid(format!("bad domain {dom}")))?;
    let mut section = Section::new(domain, shape_of(&shape, w, h)?);
    section.wall = wall;
    section.insulation = ins;
    section.lining = lin;
    Ok(RunSpec {
        system,
        level,
        section,
        material: mat.as_deref().and_then(PipeMaterial::parse),
        dn,
        bend,
        roll: caps.2,
        slope,
        points: parse_points(&pts)
            .ok_or_else(|| Error::Invalid(format!("run {id}: bad points")))?,
        caps: (caps.0 != 0, caps.1 != 0),
    })
}

/// Run ends by grid cell: tap candidates without scanning all pairs.
struct EndGrid {
    cell: f64,
    map: HashMap<(i64, i64, i64), Vec<(usize, u8)>>,
}

impl EndGrid {
    fn new(pts: &[Vec<V3>]) -> Self {
        let cell = 1.0;
        let mut map: HashMap<(i64, i64, i64), Vec<(usize, u8)>> = HashMap::new();
        for (j, p) in pts.iter().enumerate() {
            for (k, e) in [(0u8, p[0]), (1, *p.last().expect("points"))] {
                map.entry(Self::key(cell, e)).or_default().push((j, k));
            }
        }
        EndGrid { cell, map }
    }
    fn key(cell: f64, p: V3) -> (i64, i64, i64) {
        (
            (p.x / cell).floor() as i64,
            (p.y / cell).floor() as i64,
            (p.z / cell).floor() as i64,
        )
    }
    /// Ends in the cells of segment boxes (with tolerance), ascending by (run, end).
    fn near(&self, pts: &[V3]) -> Vec<(usize, u8)> {
        let mut out = vec![];
        for w in pts.windows(2) {
            let lo = Self::key(
                self.cell,
                v3(w[0].x.min(w[1].x), w[0].y.min(w[1].y), w[0].z.min(w[1].z)) - v3(TOL, TOL, TOL),
            );
            let hi = Self::key(
                self.cell,
                v3(w[0].x.max(w[1].x), w[0].y.max(w[1].y), w[0].z.max(w[1].z)) + v3(TOL, TOL, TOL),
            );
            let n = (hi.0 - lo.0 + 1) * (hi.1 - lo.1 + 1) * (hi.2 - lo.2 + 1);
            if n > self.map.len() as i64 {
                out.extend(self.map.values().flatten().copied());
                continue;
            }
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    for z in lo.2..=hi.2 {
                        out.extend(self.map.get(&(x, y, z)).into_iter().flatten().copied());
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Nearest point on a polyline: (point, segment index, distance).
fn nearest_on(pts: &[V3], q: V3) -> (V3, usize, f64) {
    let mut best = (pts[0], 0, f64::INFINITY);
    for k in 0..pts.len() - 1 {
        let (a, b) = (pts[k], pts[k + 1]);
        let d = b - a;
        let t = ((q - a).dot(d) / d.dot(d)).clamp(0.0, 1.0);
        let p = a + d * t;
        let dist = (q - p).len();
        if dist < best.2 {
            best = (p, k, dist);
        }
    }
    best
}

struct Edge {
    run: i64,
    pts: Vec<V3>,
    spec: usize,
    /// Setbacks for fittings at the ends.
    trim: [f64; 2],
    nodes: [usize; 2],
    /// A true run end (0/1) or a tap (2).
    end_tag: [u8; 2],
    /// The run's roll, for the part of the run this edge is.
    roll: Option<f64>,
}

impl Model {
    pub fn add_mep_system(&mut self, name: &str, kind: SystemKind) -> Result<i64, Error> {
        if name.trim().is_empty() {
            return invalid("system name is empty");
        }
        let c = crate::material_look::service_rgb(name, kind);
        let rgb = (c[0] as i64) << 16 | (c[1] as i64) << 8 | c[2] as i64;
        self.op("mep_system_add", |db| {
            db.execute(
                "INSERT INTO mep_system(name,kind,color) VALUES (?1,?2,?3)",
                params![name, kind.name(), rgb],
            )?;
            let id = db.last_insert_rowid();
            Ok((id, id, Inv::default().delete("mep_system", "id", id)))
        })
    }

    pub fn mep_systems(&self) -> Result<Vec<MepSystem>, Error> {
        let mut st = self
            .db
            .prepare("SELECT id,name,kind,color FROM mep_system ORDER BY id")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        let mut out = vec![];
        for x in rows {
            let (id, name, k, c) = x?;
            out.push(MepSystem {
                id,
                name,
                kind: SystemKind::parse(&k)
                    .ok_or_else(|| Error::Invalid(format!("bad system kind {k}")))?,
                color: [(c >> 16) as u8, (c >> 8) as u8, c as u8],
            });
        }
        Ok(out)
    }

    fn system_kinds(&self) -> Result<Vec<(i64, SystemKind)>, Error> {
        let mut st = self.db.prepare("SELECT id, kind FROM mep_system")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        let all: Vec<(i64, String)> = rows.collect::<Result<_, _>>()?;
        Ok(all.into_iter().filter_map(|(id, k)| Some((id, SystemKind::parse(&k)?))).collect())
    }

    /// Gives a system another kind and the colour of that kind; one undo step.
    pub fn retype_mep_system(&mut self, id: i64, kind: SystemKind) -> Result<(), Error> {
        let name: String = self.db.query_row("SELECT name FROM mep_system WHERE id=?1", [id], |r| r.get(0))?;
        let c = crate::material_look::service_rgb(&name, kind);
        let rgb = (c[0] as i64) << 16 | (c[1] as i64) << 8 | c[2] as i64;
        self.op("mep_system_retype", |db| {
            let inv = Inv::default().restore(db, "mep_system", "id", id)?;
            db.execute("UPDATE mep_system SET kind=?1, color=?2 WHERE id=?3", params![kind.name(), rgb, id])?;
            Ok(((), id, inv))
        })
    }

    /// Renames a system; one undo step. Its colour stays.
    pub fn rename_mep_system(&mut self, id: i64, name: &str) -> Result<(), Error> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return invalid("system name is empty");
        }
        self.op("mep_system_rename", |db| {
            let inv = Inv::default().restore(db, "mep_system", "id", id)?;
            if db.execute("UPDATE mep_system SET name=?1 WHERE id=?2", params![name, id])? == 0 {
                return invalid("no such system");
            }
            Ok(((), id, inv))
        })
    }

    /// Deletes a system together with its runs.
    pub fn delete_mep_system(&mut self, id: i64) -> Result<(), Error> {
        self.op("mep_system_delete", |db| {
            let inv = Inv::default()
                .restore(db, "mep_system", "id", id)?
                .restore(db, "mep_run", "system", id)?;
            db.execute("DELETE FROM mep_run WHERE system=?1", [id])?;
            if db.execute("DELETE FROM mep_system WHERE id=?1", [id])? == 0 {
                return invalid(format!("no such system {id}"));
            }
            Ok(((), id, inv))
        })
    }

    pub fn add_mep_run(&mut self, s: &RunSpec) -> Result<i64, Error> {
        let s = &dedup_points(s)?;
        check_spec(&self.db, s)?;
        self.op("mep_run_add", |db| {
            let id = write_run(db, s, None)?;
            Ok((id, id, Inv::default().delete("mep_run", "id", id)))
        })
    }

    /// Vertical riser at (x, y) from the elevation of level `from` + `dz0` to level `to` + `dz1`.
    pub fn add_mep_riser(
        &mut self,
        mut s: RunSpec,
        x: f64,
        y: f64,
        (from, dz0): (i64, f64),
        (to, dz1): (i64, f64),
    ) -> Result<i64, Error> {
        let el = |l: i64| -> Result<f64, Error> {
            self.db
                .query_row("SELECT elevation FROM level WHERE id=?1", [l], |r| r.get(0))
                .optional()?
                .ok_or_else(|| Error::Invalid(format!("no level {l}")))
        };
        let (z0, z1) = (el(from)? + dz0, el(to)? + dz1);
        s.level = from;
        s.slope = 0.0;
        s.points = vec![(x, y, z0), (x, y, z1)];
        self.add_mep_run(&s)
    }

    pub fn update_mep_run(&mut self, id: i64, s: &RunSpec) -> Result<(), Error> {
        let s = &dedup_points(s)?;
        let cur = read_run(&self.db, id).ok();
        check_edit(&self.db, s, cur.as_ref())?;
        self.op("mep_run_edit", |db| {
            let inv = Inv::default().restore(db, "mep_run", "id", id)?;
            // REPLACE in place, no DELETE: the delete trigger would drop the run's clash statuses
            let n: i64 = db.query_row("SELECT count(*) FROM mep_run WHERE id=?1", [id], |r| {
                r.get(0)
            })?;
            if n == 0 {
                return invalid(format!("no such run {id}"));
            }
            write_run(db, s, Some(id))?;
            Ok(((), id, inv))
        })
    }

    pub fn delete_mep_run(&mut self, id: i64) -> Result<(), Error> {
        self.op("mep_run_delete", |db| {
            let inv = Inv::default().restore(db, "mep_run", "id", id)?;
            if db.execute("DELETE FROM mep_run WHERE id=?1", [id])? == 0 {
                return invalid(format!("no such run {id}"));
            }
            Ok(((), id, inv))
        })
    }

    pub fn mep_run(&self, id: i64) -> Result<RunSpec, Error> {
        read_run(&self.db, id)
    }

    /// Runs of a system (all when None) by id.
    pub fn mep_runs(&self, system: Option<i64>) -> Result<Vec<i64>, Error> {
        let mut st = self
            .db
            .prepare("SELECT id FROM mep_run WHERE ?1 IS NULL OR system=?1 ORDER BY id")?;
        let r = st.query_map([system], |r| r.get(0))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    /// Component connections (all when None) in world coordinates.
    pub fn component_ports(&self, comp: Option<i64>) -> Result<Vec<WorldPort>, Error> {
        match comp {
            None => Ok(self.ports_now()?.all.clone()),
            Some(c) => match self.net_at()?.0 {
                Some(p) => Ok(p.of(c).to_vec()),
                None => self.read_ports(comp),
            },
        }
    }

    /// What the cache holds for the model as it stands, and the key of that state.
    fn net_at(&self) -> Result<(Option<Arc<Ports>>, Option<Arc<MepNetwork>>, NetKey), Error> {
        let key = self
            .drawn_rev(crate::changes::Drawn::Bodies)
            .ok_or_else(|| Error::Invalid("change journal unavailable".into()))?;
        let g = self.net_cache.0.lock().unwrap_or_else(|e| e.into_inner());
        Ok(match &*g {
            Some(n) if n.key == key => (n.ports.clone(), n.net.clone(), key),
            _ => (None, None, key),
        })
    }

    /// Keeps what was built for state `key`, beside what is kept of the same state already.
    fn net_keep(&self, key: NetKey, ports: Option<Arc<Ports>>, net: Option<Arc<MepNetwork>>) {
        let mut g = self.net_cache.0.lock().unwrap_or_else(|e| e.into_inner());
        let old = g.take().filter(|n| n.key == key);
        let (p, n, groups) = old.map_or((None, None, None), |o| (o.ports, o.net, o.groups));
        *g = Some(NetAt { key, ports: ports.or(p), net: net.or(n), groups });
    }

    /// The groups of the circuits kept for the model as it stands, and the key of that state.
    pub(crate) fn groups_at(&self) -> Result<(Option<Arc<grouping::Groups>>, NetKey), Error> {
        let key = self.net_at()?.2;
        let g = self.net_cache.0.lock().unwrap_or_else(|e| e.into_inner());
        Ok((g.as_ref().filter(|n| n.key == key).and_then(|n| n.groups.clone()), key))
    }

    pub(crate) fn groups_keep(&self, key: NetKey, groups: Arc<grouping::Groups>) {
        let mut g = self.net_cache.0.lock().unwrap_or_else(|e| e.into_inner());
        let old = g.take().filter(|n| n.key == key);
        let (ports, net) = old.map_or((None, None), |o| (o.ports, o.net));
        *g = Some(NetAt { key, ports, net, groups: Some(groups) });
    }

    /// All component connections, read once per model state.
    pub(crate) fn ports_now(&self) -> Result<Arc<Ports>, Error> {
        let (ports, _, key) = self.net_at()?;
        if let Some(p) = ports {
            return Ok(p);
        }
        let all = self.read_ports(None)?;
        let mut of: HashMap<i64, std::ops::Range<usize>> = HashMap::new();
        for (k, p) in all.iter().enumerate() {
            of.entry(p.comp).or_insert(k..k).end = k + 1;
        }
        let p = Arc::new(Ports { all, of });
        self.net_keep(key, Some(p.clone()), None);
        Ok(p)
    }

    /// The network of all systems, built once per model state.
    pub(crate) fn network_now(&self) -> Result<Arc<MepNetwork>, Error> {
        let (_, net, key) = self.net_at()?;
        if let Some(n) = net {
            return Ok(n);
        }
        let n = Arc::new(self.mep_network_with(None, &self.ports_now()?.all)?);
        self.net_keep(key, None, Some(n.clone()));
        Ok(n)
    }

    pub(crate) fn read_ports(&self, comp: Option<i64>) -> Result<Vec<WorldPort>, Error> {
        let ids: Vec<i64> = {
            let mut st = self.db.prepare(
                "SELECT c.id FROM comp c JOIN comp_type t ON t.id=c.ctype \
                 JOIN comp_family f ON f.id=t.family \
                 WHERE (?1 IS NULL OR c.id=?1) AND instr(f.def, 'connector') > 0 ORDER BY c.id",
            )?;
            let r = st.query_map([comp], |r| r.get(0))?;
            r.collect::<Result<_, _>>()?
        };
        let mut out = vec![];
        for id in ids {
            let (fam, res, _) = self.component_built(id, ddc_geom::component::Lod::Coarse)?;
            let pl = self.placement_now(id)?;
            let ports = fam
                .ports(&res)
                .map_err(|e| Error::Invalid(format!("component {id}: {e}")))?;
            for p in ports {
                let at = pl.apply(p3(p.at));
                let o = pl.apply((0.0, 0.0, 0.0));
                let d = pl.apply(p3(p.dir));
                out.push(WorldPort {
                    comp: id,
                    name: p.name,
                    domain: p.domain,
                    system: p.system,
                    side: p.side,
                    at,
                    dir: (d.0 - o.0, d.1 - o.1, d.2 - o.2),
                    size: p.size,
                    height: p.height,
                });
            }
        }
        Ok(out)
    }

    /// Network graph of a system (all systems when None).
    pub fn mep_network(&self, system: Option<i64>) -> Result<MepNetwork, Error> {
        match system {
            None => Ok((*self.network_now()?).clone()),
            Some(_) => self.mep_network_with(system, &self.ports_now()?.all),
        }
    }

    /// Network graph with already-read connections (checking all systems reads them once).
    pub(crate) fn mep_network_with(
        &self,
        system: Option<i64>,
        ports: &[WorldPort],
    ) -> Result<MepNetwork, Error> {
        let ids = self.mep_runs(system)?;
        let specs: Vec<RunSpec> = ids
            .iter()
            .map(|&i| read_run(&self.db, i))
            .collect::<Result<_, _>>()?;
        self.network_of(ids, specs, ports, None)
    }

    /// Systems whose network cannot be built (no room for a fitting, too many branches), with
    /// the reason: such a file exports no IFC and draws no services.
    pub fn mep_unbuildable(&self) -> Result<Vec<String>, Error> {
        let whole = match self.network_now() {
            Ok(_) => return Ok(vec![]),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => e,
        };
        let mut out = vec![];
        for s in self.mep_systems()? {
            match self.mep_network(Some(s.id)) {
                Ok(_) => {}
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => out.push(format!("system {}: {e}", s.name)),
            }
        }
        if out.is_empty() {
            out.push(whole.to_string());
        }
        Ok(out)
    }

    /// The network of the runs `ids` (in id order) as `specs` describe them, stored or not.
    pub(crate) fn network_of(
        &self,
        ids: Vec<i64>,
        specs: Vec<RunSpec>,
        ports: &[WorldPort],
        // a run whose corners must all be built: none is given up to fit a short leg
        strict: Option<i64>,
    ) -> Result<MepNetwork, Error> {
        // consecutive coinciding points give zero-length segments: the direction is NaN in all fittings
        let mut pts: Vec<Vec<V3>> = specs.iter().map(|s| dedup_pts(s.pts())).collect();
        // ends one over the other in plan are one joint: a slope drops the end of the first run,
        // so the later run moves in z by the same amount instead of leaving a gap at the corner
        {
            let q = |p: V3| ((p.x / TOL).round() as i64, (p.y / TOL).round() as i64);
            let drops: Vec<f64> = pts
                .iter()
                .zip(&specs)
                .map(|(p, s)| {
                    let run: f64 = p.windows(2).map(|w| v2(w[1].x - w[0].x, w[1].y - w[0].y).len()).sum();
                    s.slope.abs() / 100.0 * run
                })
                .collect();
            let mut at: HashMap<(i64, i64), Vec<(usize, bool)>> = HashMap::new();
            for i in 0..pts.len() {
                let ends = [(false, pts[i][0]), (true, *pts[i].last().unwrap())];
                let mut dz = 0.0;
                for (end, mine) in ends {
                    for &(k, e) in at.get(&q(mine)).into_iter().flatten() {
                        let o = if e { *pts[k].last().unwrap() } else { pts[k][0] };
                        let d = o.z - mine.z;
                        let bound = drops[i].max(drops[k]) + TOL;
                        if dz == 0.0
                            && specs[k].system == specs[i].system
                            && (o.x - mine.x).abs() < TOL
                            && (o.y - mine.y).abs() < TOL
                            && d.abs() >= TOL
                            && d.abs() <= bound
                        {
                            dz = d;
                        }
                    }
                }
                if dz != 0.0 {
                    for p in pts[i].iter_mut() {
                        p.z += dz;
                    }
                }
                for (end, p) in [(false, pts[i][0]), (true, *pts[i].last().unwrap())] {
                    at.entry(q(p)).or_default().push((i, end));
                }
            }
        }
        // runs that meet with an open joint: no node, tap or fitting between them
        let mut st = self.db.prepare_cached("SELECT ref, CAST(value AS TEXT) FROM prop WHERE kind='mep_run' AND key=?1")?;
        let open: HashMap<i64, String> = st
            .query_map([OPEN_JOINT], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let apart = |run: i64, tag: u8| {
            let end = match tag {
                0 => "start",
                1 => "end",
                _ => return false,
            };
            open.get(&run).is_some_and(|v| v.split(',').any(|x| x == end))
        };
        // taps: an end of one run at the middle of another in the same system; candidates are
        // ends from grid cells along the run (order j, end as in a full scan)
        let mut splits: Vec<Vec<(usize, V3)>> = vec![vec![]; ids.len()];
        let ends = EndGrid::new(&pts);
        for (i, pi) in pts.iter().enumerate() {
            for (j, end) in ends.near(pi) {
                if i == j || specs[i].system != specs[j].system || (apart(ids[j], end) && open.contains_key(&ids[i])) {
                    continue;
                }
                let pj = &pts[j];
                {
                    let e = if end == 0 {
                        pj[0]
                    } else {
                        *pj.last().expect("points")
                    };
                    let (q, k, d) = nearest_on(pi, e);
                    let near_end = (q - pi[0]).len() < TOL || (q - *pi.last().unwrap()).len() < TOL;
                    if d < TOL && !near_end && !splits[i].iter().any(|s| (s.1 - q).len() < TOL) {
                        splits[i].push((k, q));
                    }
                }
            }
        }
        let mut edges: Vec<Edge> = vec![];
        for (i, p) in pts.iter().enumerate() {
            let mut sp = splits[i].clone();
            sp.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then(((a.1 - p[a.0]).len()).total_cmp(&(b.1 - p[b.0]).len()))
            });
            let from = edges.len();
            let mut cur = vec![p[0]];
            let mut tag0 = 0u8;
            let mut k = 0;
            for seg in 0..p.len() - 1 {
                while k < sp.len() && sp[k].0 == seg {
                    cur.push(sp[k].1);
                    edges.push(Edge {
                        run: ids[i],
                        pts: std::mem::take(&mut cur),
                        spec: i,
                        trim: [0.0; 2],
                        nodes: [0; 2],
                        end_tag: [tag0, 2],
                        roll: specs[i].roll,
                    });
                    cur = vec![sp[k].1];
                    tag0 = 2;
                    k += 1;
                }
                cur.push(p[seg + 1]);
            }
            edges.push(Edge {
                run: ids[i],
                pts: cur,
                spec: i,
                trim: [0.0; 2],
                nodes: [0; 2],
                end_tag: [tag0, 1],
                roll: specs[i].roll,
            });
            if let (Some(r), false) = (specs[i].roll, sp.is_empty()) {
                for e in &mut edges[from..] {
                    e.roll = Some(mep::part_roll(p, r, &e.pts));
                }
            }
        }
        // nodes by tolerance grid
        let mut net = MepNetwork::default();
        let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
        let key = |p: V3| {
            (
                (p.x / TOL).floor() as i64,
                (p.y / TOL).floor() as i64,
                (p.z / TOL).floor() as i64,
            )
        };
        let mut node_pts: Vec<V3> = vec![];
        let mut arms: Vec<Vec<(usize, usize)>> = vec![];
        #[allow(clippy::needless_range_loop)]
        for ei in 0..edges.len() {
            for end in 0..2 {
                let p = if end == 0 {
                    edges[ei].pts[0]
                } else {
                    *edges[ei].pts.last().unwrap()
                };
                let (kx, ky, kz) = key(p);
                let mut found = None;
                let alone = apart(edges[ei].run, edges[ei].end_tag[end]);
                'f: for dx in -1..=1 {
                    if alone {
                        break;
                    }
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            for &n in grid.get(&(kx + dx, ky + dy, kz + dz)).into_iter().flatten() {
                                if (node_pts[n] - p).len() < TOL {
                                    found = Some(n);
                                    break 'f;
                                }
                            }
                        }
                    }
                }
                let n = found.unwrap_or_else(|| {
                    node_pts.push(p);
                    arms.push(vec![]);
                    if !alone {
                        grid.entry((kx, ky, kz))
                            .or_default()
                            .push(node_pts.len() - 1);
                    }
                    node_pts.len() - 1
                });
                edges[ei].nodes[end] = n;
                arms[n].push((ei, end));
            }
        }
        for (n, &at) in node_pts.iter().enumerate() {
            let dom = specs[edges[arms[n][0].0].spec].section.domain;
            let port = ports.iter().find(|p| {
                let d = v3(p.at.0, p.at.1, p.at.2) - at;
                d.len() < PORT_TOL
                    && (p.domain == dom
                        || matches!(
                            (p.domain, dom),
                            (
                                Domain::Conduit | Domain::CableTray,
                                Domain::Conduit | Domain::CableTray
                            )
                        ))
            });
            net.nodes.push(MepNode {
                at: p3(at),
                arms: arms[n]
                    .iter()
                    .map(|&(e, end)| (edges[e].run, edges[e].end_tag[end]))
                    .collect(),
                port: port.map(|p| (p.comp, p.name.clone())),
                fitting: None,
            });
        }
        // direction in which a branch leaves the node
        // from the first point distinct from the node: a repeated point gives a zero vector (NaN mesh)
        let depart = |e: &Edge, end: usize| -> V3 {
            let p = &e.pts;
            let o = if end == 0 { p[0] } else { p[p.len() - 1] };
            let far = |q: &V3| (*q - o).len() > 1e-9;
            let q = if end == 0 { p.iter().find(|q| far(q)) } else { p.iter().rev().find(|q| far(q)) };
            q.map(|q| (*q - o).normalized()).unwrap_or(v3(1.0, 0.0, 0.0))
        };
        // a fitting lies as the run it belongs to does where that keeps a roll
        let lies = |e: &Edge, end: usize, d: V3| -> Frame {
            let plain = mep::start_frame(d);
            let Some(roll) = e.roll else { return plain };
            let (first, last) = mep::end_frames(&e.pts, Some(roll));
            let side = if end == 0 { first.side } else { last.side };
            let side = if side.dot(plain.side) < -1e-9 { side * -1.0 } else { side };
            Frame { side, up: d.cross(side).normalized() }
        };
        for n in 0..node_pts.len() {
            let at = node_pts[n];
            let a = &arms[n];
            let secs: Vec<Section> = a.iter().map(|x| specs[edges[x.0].spec].section).collect();
            let labels: Vec<String> = a
                .iter()
                .map(|x| specs[edges[x.0].spec].size_label())
                .collect();
            let sec = |k: usize| secs[k];
            let label = |k: usize| labels[k].clone();
            let runs: Vec<i64> = {
                let mut r: Vec<i64> = a.iter().map(|x| edges[x.0].run).collect();
                r.dedup();
                r
            };
            let fit =
                |kind: FittingKind, size: String, qty: Qty, mesh: Mesh, net: &mut MepNetwork| {
                    net.nodes[n].fitting = Some(kind.clone());
                    net.fittings.push(Fitting {
                        kind,
                        at: p3(at),
                        runs: runs.clone(),
                        size,
                        qty,
                    });
                    net.fitting_meshes.push((net.fittings.len() - 1, mesh));
                };
            match a.len() {
                1 => {
                    let (e, end) = a[0];
                    let s = &specs[edges[e].spec];
                    let tag = edges[e].end_tag[end];
                    let capped = (tag == 0 && s.caps.0) || (tag == 1 && s.caps.1);
                    if net.nodes[n].port.is_some() {
                    } else if capped {
                        let l = mep::cap_length(&s.section);
                        edges[e].trim[end] += l;
                        let d = depart(&edges[e], end);
                        let f = lies(&edges[e], end, d);
                        let piece = Piece::Straight {
                            a: at,
                            b: at + d * l,
                            frame: f,
                        };
                        let mut q = mep::qty_along(&s.section, l);
                        q.volume = 0.0;
                        net.fitting_pieces.push((edges[e].run, piece, s.section));
                        let mesh = mep::sweep(s.section.envelope(), &piece.samples(8), 24);
                        fit(FittingKind::Cap, label(0), q, mesh, &mut net);
                    } else {
                        net.open_ends.push((edges[e].run, p3(at)));
                    }
                }
                2 => {
                    let (d0, d1) = (
                        depart(&edges[a[0].0], a[0].1),
                        depart(&edges[a[1].0], a[1].1),
                    );
                    let (s0, s1) = (sec(0), sec(1));
                    let turn = PI_M - d0.dot(d1).clamp(-1.0, 1.0).acos();
                    if s0 != s1 && turn > CORNER_MIN_TURN && turn < PI_M - CORNER_MIN_TURN {
                        // elbow of the smaller section at the corner, transition on the larger branch: there is
                        // usually room, and the transition rings are perpendicular to its axis
                        let (ks, kb) = if s0.envelope().area() <= s1.envelope().area() {
                            (0, 1)
                        } else {
                            (1, 0)
                        };
                        let (ds, db) = if ks == 0 { (d0, d1) } else { (d1, d0) };
                        let (ss, sb) = (sec(ks), sec(kb));
                        let inc = -ds;
                        let axis = inc.cross(db).normalized();
                        let fr = lies(&edges[a[ks].0], a[ks].1, inc);
                        let r = specs[edges[a[ks].0].spec].radius(axis.cross(fr.up).len() < 1e-6);
                        let t = r * (turn / 2.0).tan();
                        let l = mep::transition_length(&ss, &sb);
                        edges[a[ks].0].trim[a[ks].1] += t;
                        edges[a[kb].0].trim[a[kb].1] += t + l;
                        let start = at + ds * t;
                        let piece = Piece::Elbow {
                            center: start + axis.cross(inc) * r,
                            start,
                            end: at + db * t,
                            corner: at,
                            axis,
                            radius: r,
                            angle: turn,
                            frame: fr,
                        };
                        net.pieces.push((edges[a[ks].0].run, piece, ss));
                        fit(
                            FittingKind::Elbow,
                            label(ks),
                            mep::qty_along(&ss, piece.length()),
                            mep::sweep(ss.envelope(), &piece.samples(8), 24),
                            &mut net,
                        );
                        net.tapers.push(Taper {
                            run: edges[a[kb].0].run,
                            ends: [(ss, at + db * t), (sb, at + db * (t + l))],
                            frame: lies(&edges[a[kb].0], a[kb].1, db),
                        });
                        let mesh = mep::loft(
                            ss.envelope(),
                            sb.envelope(),
                            at + db * t,
                            at + db * (t + l),
                            lies(&edges[a[kb].0], a[kb].1, db),
                            32,
                        );
                        fit(
                            FittingKind::Transition,
                            format!("{}-{}", label(ks), label(kb)),
                            mep::transition_qty(&ss, &sb, l),
                            mesh,
                            &mut net,
                        );
                        if let Some(f) = net.fittings.last_mut() {
                            f.at = p3(at + db * (t + l / 2.0));
                        }
                    } else if s0 != s1 {
                        let l = mep::transition_length(&s0, &s1);
                        edges[a[0].0].trim[a[0].1] += l / 2.0;
                        edges[a[1].0].trim[a[1].1] += l / 2.0;
                        let f = lies(&edges[a[1].0], a[1].1, d1);
                        net.tapers.push(Taper {
                            run: edges[a[1].0].run,
                            ends: [(s0, at + d0 * (l / 2.0)), (s1, at + d1 * (l / 2.0))],
                            frame: f,
                        });
                        let mesh = mep::loft(
                            s0.envelope(),
                            s1.envelope(),
                            at + d0 * (l / 2.0),
                            at + d1 * (l / 2.0),
                            f,
                            32,
                        );
                        fit(
                            FittingKind::Transition,
                            format!("{}-{}", label(0), label(1)),
                            mep::transition_qty(&s0, &s1, l),
                            mesh,
                            &mut net,
                        );
                    } else if turn > 1e-6 {
                        let s = &specs[edges[a[0].0].spec];
                        let inc = -d0;
                        let axis = inc.cross(d1).normalized();
                        let fr = lies(&edges[a[0].0], a[0].1, inc);
                        let r = s.radius(axis.cross(fr.up).len() < 1e-6);
                        let t = r * (turn / 2.0).tan();
                        edges[a[0].0].trim[a[0].1] += t;
                        edges[a[1].0].trim[a[1].1] += t;
                        let start = at + d0 * t;
                        let piece = Piece::Elbow {
                            center: start + axis.cross(inc) * r,
                            start,
                            end: at + d1 * t,
                            corner: at,
                            axis,
                            radius: r,
                            angle: turn,
                            frame: fr,
                        };
                        net.pieces.push((edges[a[0].0].run, piece, s0));
                        fit(
                            FittingKind::Elbow,
                            label(0),
                            mep::qty_along(&s0, piece.length()),
                            mep::sweep(s0.envelope(), &piece.samples(8), 24),
                            &mut net,
                        );
                    }
                }
                k @ 3.. => {
                    let ds: Vec<V3> = a.iter().map(|&(e, end)| depart(&edges[e], end)).collect();
                    // the main line is the most opposed pair
                    let mut best = (0, 1, 2.0);
                    for i in 0..k {
                        for j in i + 1..k {
                            let c = ds[i].dot(ds[j]);
                            if c < best.2 {
                                best = (i, j, c);
                            }
                        }
                    }
                    let main = sec(best.0);
                    let leg = mep::junction_leg(&main);
                    let half = main.envelope().wh().0.max(main.envelope().wh().1) / 2.0;
                    let mut q = Qty::default();
                    let mut ms = vec![];
                    for (i, &(e, end)) in a.iter().enumerate() {
                        edges[e].trim[end] += leg;
                        let s = sec(i);
                        let piece = Piece::Straight {
                            a: at,
                            b: at + ds[i] * leg,
                            frame: lies(&edges[e], end, ds[i]),
                        };
                        let along = if i == best.0 || i == best.1 {
                            leg
                        } else {
                            leg - half
                        };
                        q += mep::qty_along(&s, along.max(0.0));
                        net.fitting_pieces.push((edges[e].run, piece, s));
                        ms.push(mep::sweep(s.envelope(), &piece.samples(8), 24));
                    }
                    // more legs than four (a riser through a crossing) still meet in one cross
                    let kind = if k == 3 {
                        FittingKind::Tee
                    } else {
                        FittingKind::Cross
                    };
                    fit(kind, label(best.0), q, mep::merge(&ms), &mut net);
                }
                k => {
                    return Err(Error::Geom(format!(
                        "node at {:?}: {k} branches",
                        p3(at)
                    )))
                }
            }
        }
        for e in &edges {
            let s = &specs[e.spec];
            let route = if strict == Some(e.run) { mep::route_rolled } else { route_fitted };
            let pieces = route(&e.pts, &|u| s.radius(u), (e.trim[0], e.trim[1]), e.roll)
                .map_err(|x| {
                    let len: f64 = e.pts.windows(2).map(|w| (w[1] - w[0]).len()).sum();
                    let pts: Vec<String> = e
                        .pts
                        .iter()
                        .map(|p| format!("({:.4}, {:.4}, {:.4})", p.x, p.y, p.z))
                        .collect();
                    Error::Geom(format!(
                        "run {}: {x} (axis {len:.3} m, end trims {:.3} and {:.3} m, radius {:.3} m, \
                         points {})",
                        e.run,
                        e.trim[0],
                        e.trim[1],
                        s.radius(false),
                        pts.join(" ")
                    ))
                })?;
            for p in pieces {
                if let Piece::Elbow { .. } = p {
                    net.fittings.push(Fitting {
                        kind: FittingKind::Elbow,
                        at: p3(match p {
                            Piece::Elbow { corner, .. } => corner,
                            _ => unreachable!(),
                        }),
                        runs: vec![e.run],
                        size: s.size_label(),
                        qty: mep::qty_along(&s.section, p.length()),
                    });
                    let m = mep::sweep(s.section.envelope(), &p.samples(8), 24);
                    net.fitting_meshes.push((net.fittings.len() - 1, m));
                }
                net.pieces.push((e.run, p, s.section));
            }
            net.edges.push((e.run, e.nodes[0], e.nodes[1]));
        }
        Ok(net)
    }

    /// Quantities: straight length by size, fittings by kind, total.
    pub fn mep_quantities(&self, system: Option<i64>) -> Result<MepQty, Error> {
        let net = self.mep_network(system)?;
        let mut sizes: Vec<SizeRow> = vec![];
        let mut total = Qty::default();
        let mut sys_of: HashMap<i64, (i64, String, Option<PipeMaterial>)> = HashMap::new();
        for id in self.mep_runs(system)? {
            let s = read_run(&self.db, id)?;
            sys_of.insert(id, (s.system, s.size_label(), s.material));
        }
        for (run, p, sec) in &net.pieces {
            if let Piece::Straight { .. } = p {
                let q = mep::qty_along(sec, p.length());
                total += q;
                let (sys, size, material) = sys_of[run].clone();
                match sizes
                    .iter_mut()
                    .find(|r| r.system == sys && r.size == size && r.domain == sec.domain && r.material == material)
                {
                    Some(r) => {
                        r.length += q.length;
                        r.surface += q.surface;
                        r.volume += q.volume;
                        r.insulation += q.insulation;
                    }
                    None => sizes.push(SizeRow {
                        system: sys,
                        domain: sec.domain,
                        material,
                        size,
                        length: q.length,
                        surface: q.surface,
                        volume: q.volume,
                        insulation: q.insulation,
                    }),
                }
            }
        }
        let mut fittings: Vec<(&'static str, String, usize)> = vec![];
        for f in &net.fittings {
            total += f.qty;
            match fittings
                .iter_mut()
                .find(|x| x.0 == f.kind.name() && x.1 == f.size)
            {
                Some(x) => x.2 += 1,
                None => fittings.push((f.kind.name(), f.size.clone(), 1)),
            }
        }
        let key = |r: &SizeRow| (r.system, r.size.clone(), r.material.map(PipeMaterial::name));
        sizes.sort_by_key(key);
        fittings.sort();
        Ok(MepQty {
            sizes,
            fittings,
            total,
        })
    }

    /// Network bodies: route pieces and node fittings with the system color.
    pub fn mep_meshes(&self, system: Option<i64>) -> Result<Vec<(i64, [u8; 3], Mesh)>, Error> {
        let net = self.mep_network(system)?;
        let colors = self.run_colors()?;
        let mut out = vec![];
        for (run, p, s) in &net.pieces {
            if let Piece::Straight { .. } = p {
                out.push((
                    *run,
                    colors[run],
                    mep::sweep(s.envelope(), &p.samples(8), 24),
                ));
            }
        }
        for (i, m) in net.fitting_meshes {
            let run = net.fittings[i].runs[0];
            out.push((run, colors[&run], m));
        }
        Ok(out)
    }

    /// The bodies of one run, from the network the model keeps: that of all systems, or of its own
    /// when another system cannot be built.
    pub(crate) fn mep_run_meshes(&self, run: i64) -> Result<Vec<Mesh>, Error> {
        let of = |net: &MepNetwork| -> Vec<Mesh> {
            let straight = net.pieces.iter().filter(|x| x.0 == run && matches!(x.1, Piece::Straight { .. }));
            let fitting = net.fitting_meshes.iter().filter(|x| net.fittings[x.0].runs[0] == run);
            straight.map(|(_, p, s)| mep::sweep(s.envelope(), &p.samples(8), 24)).chain(fitting.map(|x| x.1.clone())).collect()
        };
        match self.network_now() {
            Ok(net) => Ok(of(&net)),
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(_) => {
                let sys = self.db.query_row("SELECT system FROM mep_run WHERE id=?1", [run], |r| r.get(0))?;
                Ok(of(&self.mep_network(Some(sys))?))
            }
        }
    }

    fn run_colors(&self) -> Result<HashMap<i64, [u8; 3]>, Error> {
        let sys: HashMap<i64, [u8; 3]> = self
            .mep_systems()?
            .into_iter()
            .map(|s| (s.id, s.color))
            .collect();
        let mut st = self.db.prepare("SELECT id, system FROM mep_run")?;
        let r = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = HashMap::new();
        for x in r {
            let (id, s) = x?;
            out.insert(id, sys.get(&s).copied().unwrap_or([0, 0, 0]));
        }
        Ok(out)
    }

    /// Network intersections with structures (walls, slabs, columns, beams), volume > `min_volume`.
    /// (run, structure) pairs with the total volume; ordered by run, kind and id.
    pub fn mep_clashes(
        &self,
        system: Option<i64>,
        min_volume: f64,
    ) -> Result<Vec<MepClash>, Error> {
        let (a_runs, a) = run_bodies(&self.mep_network(system)?, None);
        let (b_ids, b) = self.structure_bodies()?;
        let mut acc: Vec<MepClash> = vec![];
        for h in clash::clashes(&a, &b, 0.0) {
            let (run, (kind, id)) = (a_runs[h.a], b_ids[h.b]);
            match acc
                .iter_mut()
                .find(|c| c.run == run && c.other == kind && c.other_id == id)
            {
                Some(c) => c.volume += h.volume,
                None => acc.push(MepClash {
                    run,
                    other: kind,
                    other_id: id,
                    volume: h.volume,
                }),
            }
        }
        acc.retain(|c| c.volume > min_volume);
        acc.sort_by(|x, y| (x.run, x.other, x.other_id).cmp(&(y.run, y.other, y.other_id)));
        Ok(acc)
    }

    /// How many elements of this model run `id` goes through by more than `min_volume`. Only what
    /// the run's box can meet is built; None: that is still more than `limit` runs and elements.
    pub fn mep_run_clashes(&self, id: i64, min_volume: f64, limit: usize) -> Result<Option<usize>, Error> {
        let system = self.mep_run(id)?.system;
        let runs = self.mep_runs(Some(system))?.len();
        let Some(room) = limit.checked_sub(runs) else { return Ok(None) };
        let (_, a) = run_bodies(&self.mep_network(Some(system))?, Some(id));
        let Some(near) = a.iter().map(|b| b.aabb).reduce(|x, y| x.union(&y)) else {
            return Ok(Some(0));
        };
        let Some((ids, b)) = self.structure_bodies_in(Some(&near), room)? else {
            return Ok(None);
        };
        let mut volumes: HashMap<(&str, i64), f64> = HashMap::new();
        for h in clash::clashes(&a, &b, 0.0) {
            *volumes.entry(ids[h.b]).or_default() += h.volume;
        }
        Ok(Some(volumes.values().filter(|v| **v > min_volume).count()))
    }

    /// Structure bodies for intersections: walls (arc walls by chords, under their top profile), slabs (with
    /// openings and shafts, no slope), columns and beams (convex, a bent beam in slices).
    pub(crate) fn structure_bodies(&self) -> Result<Bodies, Error> {
        Ok(self.structure_bodies_in(None, usize::MAX)?.unwrap_or_default())
    }

    /// [`Model::structure_bodies`] of what meets the box `near`; None: more than `limit` walls,
    /// slabs and members would have to be built (members are only built all together).
    fn structure_bodies_in(&self, near: Option<&Aabb>, limit: usize) -> Result<Option<Bodies>, Error> {
        let (mut ids, mut out) = (vec![], vec![]);
        let members: i64 = self.db.query_row(
            "SELECT (SELECT count(*) FROM col) + (SELECT count(*) FROM beam)",
            [],
            |r| r.get(0),
        )?;
        let mut count = members as usize;
        if count > limit {
            return Ok(None);
        }
        let meets = |lo: V2, hi: V2, z0: f64, z1: f64| {
            near.is_none_or(|n| {
                lo.x <= n.max.x && n.min.x <= hi.x && lo.y <= n.max.y && n.min.y <= hi.y
                    && z0 <= n.max.z && n.min.z <= z1
            })
        };
        {
            let mut st = self.db.prepare(
                "SELECT w.id,w.ax,w.ay,w.bx,w.by,w.base_offset+l.elevation,w.height,w.offset0,w.bulge,\
                 (SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype), w.top_profile \
                 FROM wall w JOIN level l ON l.id=w.level ORDER BY w.id",
            )?;
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    [r.get::<_, f64>(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
                    (r.get::<_, f64>(5)?, r.get::<_, f64>(6)?),
                    r.get::<_, Option<f64>>(7)?,
                    r.get::<_, f64>(8)?,
                    r.get::<_, Option<f64>>(9)?.unwrap_or(0.0),
                    r.get::<_, Option<String>>(10)?,
                ))
            })?;
            let mut opens: HashMap<i64, Vec<[f64; 4]>> = HashMap::new();
            {
                let mut so = self
                    .db
                    .prepare("SELECT wall, along, width, sill, height FROM opening")?;
                let r = so.query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        [r.get::<_, f64>(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
                    ))
                })?;
                for x in r {
                    let (w, o) = x?;
                    opens.entry(w).or_default().push(o);
                }
            }
            let mut walls = vec![];
            for x in rows {
                let w = x?;
                let (_, [ax, ay, bx, by], (z0, h), off0, bulge, thick, top) = &w;
                let pts = arc_points(v2(*ax, *ay), v2(*bx, *by), *bulge);
                let grow = thick + off0.map_or(0.0, f64::abs);
                let lo = pts.iter().fold(v2(f64::MAX, f64::MAX), |m, p| v2(m.x.min(p.x), m.y.min(p.y)));
                let hi = pts.iter().fold(v2(f64::MIN, f64::MIN), |m, p| v2(m.x.max(p.x), m.y.max(p.y)));
                // a drawn top may reach over the wall's height
                let high = if top.is_some() { f64::MAX } else { z0 + h };
                if meets(v2(lo.x - grow, lo.y - grow), v2(hi.x + grow, hi.y + grow), *z0, high) {
                    walls.push(w);
                }
            }
            count += walls.len();
            if count > limit {
                return Ok(None);
            }
            for (id, [ax, ay, bx, by], (z0, h), off0, bulge, t, top) in walls {
                if ddc_geom::cancel::requested() {
                    return Err(Error::Cancelled);
                }
                let top = top.as_deref().and_then(crate::walls::parse_top_profile);
                let off = off0.map(|o| o - t / 2.0).unwrap_or(0.0);
                let (a, b) = (v2(ax, ay), v2(bx, by));
                let pts = arc_points(a, b, bulge);
                // an opening's `along` is the arc length; arc_points chords are equal, so linear along the chord
                let seg = arc_len(a, b, bulge) / (pts.len() - 1) as f64;
                let voids = if bulge == 0.0 { self.wall_voids(id)?.0 } else { vec![] };
                let mut pieces = vec![];
                for (k, w) in pts.windows(2).enumerate() {
                    // a zero-length wall has no volume, so it is absent from clashes
                    if !(seg > 1e-9) {
                        continue;
                    }
                    let s0 = seg * k as f64;
                    let at = |u: f64| w[0] + (w[1] - w[0]) * ((u - s0) / seg);
                    let parts = match &top {
                        Some(p) => ddc_geom::top::pieces(p, s0, s0 + seg),
                        None => vec![(s0, h, s0 + seg, h)],
                    };
                    for (ua, ha, ub, hb) in parts {
                        // half-space under a sloped top
                        let d = at(ub) - at(ua);
                        let under = (d.len() > 1e-9 && (hb - ha).abs() > 1e-12).then(|| {
                            let g = d * ((hb - ha) / d.dot(d));
                            let k = (1.0 + g.dot(g)).sqrt();
                            (v3(-g.x / k, -g.y / k, 1.0 / k), (z0 + ha - g.dot(at(ua))) / k)
                        });
                        let mut add = |u0: f64, u1: f64, zl: f64, zh: f64, sign: f64| {
                            let fp = clash::wall_footprint(at(u0), at(u1), t, off);
                            if u1 - u0 <= 1e-9 || zh - zl <= 1e-9 || fp.len() < 3 {
                                return;
                            }
                            let c = Convex::prism(&fp, zl, zh);
                            let c = match under {
                                Some((n, far)) => c.clip(n, far),
                                None => c,
                            };
                            if !c.faces.is_empty() {
                                pieces.push((c, sign));
                            }
                        };
                        let zt = z0 + ha.max(hb);
                        add(ua, ub, z0, zt, 1.0);
                        let doors = opens.get(&id).into_iter().flatten();
                        // openings (doors, windows, sleeves) are subtracted: same outline, part of the chord
                        for &[along, width, sill, oh] in opens.get(&id).into_iter().flatten() {
                            add(along.max(ua), (along + width).min(ub), z0 + sill.max(0.0), (z0 + sill + oh).min(zt), -1.0);
                        }
                        if voids.is_empty() || ub - ua <= 1e-9 {
                            continue;
                        }
                        // niches and holes of the drawn outline, under this top, through the thickness
                        let dir = (b - a) * (1.0 / seg);
                        let n = v2(-dir.y, dir.x);
                        let across = clash::wall_footprint(a, b, t, off);
                        let ys = across.iter().map(|&p| (p - a).dot(n));
                        let (y0, y1) = ys.fold((f64::MAX, f64::MIN), |m, y| (m.0.min(y), m.1.max(y)));
                        let mut through = |ring: &[V2], sign: f64| {
                            if ring.len() < 3 || ddc_geom::poly::area(ring).abs() < 1e-9 {
                                return;
                            }
                            for tri in ddc_geom::poly::triangulate(ring) {
                                let base: Vec<_> = tri
                                    .iter()
                                    .map(|&i| {
                                        let at = a + dir * ring[i].x + n * y0;
                                        v3(at.x, at.y, z0 + ring[i].y)
                                    })
                                    .collect();
                                let c = Convex::extrude(&base, v3(n.x, n.y, 0.0) * (y1 - y0));
                                if !c.faces.is_empty() {
                                    pieces.push((c, sign));
                                }
                            }
                        };
                        let face = [v2(ua, 0.0), v2(ub, 0.0), v2(ub, hb), v2(ua, ha)];
                        for void in &voids {
                            let void: Vec<_> = void.iter().map(|q| v2(q.0, q.1)).collect();
                            let cut = ddc_geom::poly::clip_convex(&void, &face);
                            through(&cut, -1.0);
                            // where an opening lies over the void both took it away: give one back
                            for &[along, width, sill, oh] in doors.clone() {
                                let (s0, s1) = (sill.max(0.0), sill + oh);
                                let door = [v2(along, s0), v2(along + width, s0), v2(along + width, s1), v2(along, s1)];
                                if cut.len() >= 3 {
                                    through(&ddc_geom::poly::clip_convex(&cut, &door), 1.0);
                                }
                            }
                        }
                    }
                }
                ids.push(("wall", id));
                out.push(Body::new(pieces));
            }
        }
        let slabs: Vec<(i64, f64, f64)> = {
            let mut st = self.db.prepare(
                "SELECT s.id, l.elevation + s.offset, \
                 (SELECT SUM(thickness) FROM slab_type_layer WHERE stype=s.stype) \
                 FROM slab s JOIN level l ON l.id=s.level ORDER BY s.id",
            )?;
            let r = st.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
                ))
            })?;
            r.collect::<Result<_, _>>()?
        };
        let mut near_slabs = vec![];
        for (id, top, t) in slabs {
            let at: [Option<f64>; 4] = self.db.query_row(
                "SELECT min(x),min(y),max(x),max(y) FROM slab_vertex WHERE slab=?1",
                [id],
                |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]),
            )?;
            let [Some(x0), Some(y0), Some(x1), Some(y1)] = at else { continue };
            if meets(v2(x0, y0), v2(x1, y1), top - t, top) {
                near_slabs.push((id, top, t));
            }
        }
        count += near_slabs.len();
        if count > limit {
            return Ok(None);
        }
        for (id, top, t) in near_slabs {
            let mut rings: Vec<Vec<V2>> = vec![];
            let mut st = self
                .db
                .prepare("SELECT ring,x,y FROM slab_vertex WHERE slab=?1 ORDER BY ring, idx")?;
            let r = st.query_map([id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, f64>(2)?,
                ))
            })?;
            for x in r {
                let (ring, x, y) = x?;
                while rings.len() <= ring as usize {
                    rings.push(vec![]);
                }
                rings[ring as usize].push(v2(x, y));
            }
            if rings.is_empty() {
                continue;
            }
            // shafts and sketched openings are out of the slab, as in its mesh and quantities
            let cut = crate::cuts::cut_region(&self.db, "slab", id, &rings, top - t, top)?;
            let mut pieces = vec![];
            for (outer, holes) in &cut.pieces {
                for (ring, sign) in std::iter::once((outer, 1.0)).chain(holes.iter().map(|h| (h, -1.0))) {
                    let tris = ddc_geom::poly::convex_pieces(ring);
                    pieces.extend(tris.iter().map(|c| (Convex::prism(c, top - t, top), sign)));
                }
            }
            ids.push(("slab", id));
            out.push(Body::new(pieces));
        }
        let arcs: HashMap<i64, V2> = {
            let mut st = self.db.prepare("SELECT id, bx-ax, by-ay FROM beam WHERE bulge<>0")?;
            let r = st.query_map([], |r| Ok((r.get(0)?, v2(r.get(1)?, r.get(2)?))))?;
            r.collect::<Result<_, _>>()?
        };
        // one build of all members: per-id lookups would rebuild every node each time
        for (kind, id, _, m) in self.member_meshes()? {
            let along = arcs.get(&id).filter(|_| kind == "beam").map(|d| (*d, 8));
            if let Some(b) = Body::around(&m.positions, &m.triangles, along) {
                ids.push((kind, id));
                out.push(b);
                continue;
            }
            let b = clash::Aabb::of(m.positions.iter().copied());
            let rect = [
                v2(b.min.x, b.min.y),
                v2(b.max.x, b.min.y),
                v2(b.max.x, b.max.y),
                v2(b.min.x, b.max.y),
            ];
            ids.push((kind, id));
            out.push(Body::solid(Convex::prism(&rect, b.min.z, b.max.z)));
        }
        Ok(Some((ids, out)))
    }

    /// Network plan of a level: pieces passing between this level's elevation and the next level's.
    pub fn mep_plan(&self, level: i64, detail: Detail) -> Result<Vec<MepPlanPrim>, Error> {
        let levels = crate::walls::levels(&self.db)?;
        let el = levels
            .iter()
            .find(|l| l.0 == level)
            .map(|l| l.1)
            .ok_or_else(|| Error::Invalid(format!("no level {level}")))?;
        let top = levels
            .iter()
            .map(|l| l.1)
            .filter(|&e| e > el + 1e-9)
            .fold(f64::INFINITY, f64::min);
        // the lowest level also shows what lies under it (drains in the ground)
        let floor = if levels.iter().any(|l| l.1 < el - 1e-9) { el - 1e-9 } else { f64::NEG_INFINITY };
        let net = self.network_now()?;
        let colors = self.run_colors()?;
        let mut out = vec![];
        for (run, p, s) in net.pieces.iter().chain(&net.fitting_pieces) {
            let (a, b) = p.ends();
            let (z0, z1) = (a.z.min(b.z), a.z.max(b.z));
            if z1 < floor || z0 >= top {
                continue;
            }
            for prim in mep::plan(s.envelope(), p, detail, 24) {
                out.push(MepPlanPrim {
                    run: *run,
                    color: colors[run],
                    prim,
                });
            }
        }
        for t in &net.tapers {
            let (a, b) = (t.ends[0].1.z, t.ends[1].1.z);
            if a.max(b) < floor || a.min(b) >= top {
                continue;
            }
            for prim in mep::loft_plan(t.by(Section::envelope), t.frame, detail) {
                out.push(MepPlanPrim { run: t.run, color: colors[&t.run], prim });
            }
        }
        Ok(out)
    }

    /// Network section by plane `n·x = c`: outlines of straight runs.
    pub fn mep_section(&self, n: (f64, f64, f64), c: f64) -> Result<Vec<(i64, Contour)>, Error> {
        let plane = Plane {
            n: v3(n.0, n.1, n.2).normalized(),
            c: c / v3(n.0, n.1, n.2).len(),
        };
        let net = self.network_now()?;
        let mut out = vec![];
        for (run, p, s) in &net.pieces {
            if let Some(r) = mep::section_cut(s.envelope(), p, plane, 24) {
                out.push((*run, r.into_iter().map(p3).collect()));
            }
        }
        Ok(out)
    }

    /// Connects a component to the nearest run of the system: a stub from the connection point
    /// along its direction, then vertical and horizontal legs to the run (a tap is a tee).
    pub fn mep_connect(&mut self, comp: i64, connector: &str, system: i64) -> Result<i64, Error> {
        let port = self
            .component_ports(Some(comp))?
            .into_iter()
            .find(|p| p.name == connector)
            .ok_or_else(|| {
                Error::Invalid(format!("component {comp} has no connector {connector}"))
            })?;
        let mut best: Option<(V3, f64, RunSpec)> = None;
        let p = v3(port.at.0, port.at.1, port.at.2);
        let d = v3(port.dir.0, port.dir.1, port.dir.2).normalized();
        for id in self.mep_runs(Some(system))? {
            let s = read_run(&self.db, id)?;
            if s.section.domain != port.domain {
                continue;
            }
            let (q, _, dist) = nearest_on(&s.pts(), p);
            if best.as_ref().is_none_or(|b| dist < b.1) {
                best = Some((q, dist, s));
            }
        }
        let Some((_, _, main)) = best else {
            return invalid(format!("system {system} has no {} run", port.domain.name()));
        };
        let mp = main.pts();
        let stub = (port.size * 3.0).max(0.1);
        let a = p + d * stub;
        let (q0, _, _) = nearest_on(&mp, a);
        let b = v3(a.x, a.y, q0.z);
        let (q, _, _) = nearest_on(&mp, b);
        let mut pts = vec![p, a];
        for x in [b, q] {
            if (x - *pts.last().unwrap()).len() > TOL {
                pts.push(x);
            }
        }
        let mut spec = match (main.material, main.section.domain) {
            (Some(m), Domain::Pipe) => {
                let dn = (port.size * 1000.0).round() as u32;
                let size = m
                    .sizes()
                    .into_iter()
                    .find(|s| s.dn >= dn)
                    .ok_or_else(|| Error::Invalid(format!("no DN{dn} in {}", m.name())))?;
                RunSpec::pipe(system, main.level, m, size.dn, vec![])?
            }
            _ => {
                let mut sec = main.section;
                sec.shape = match port.height {
                    Some(h) => Shape::Rect { w: port.size, h },
                    None => Shape::Round { d: port.size },
                };
                RunSpec::new(system, main.level, sec, vec![])
            }
        };
        spec.level = main.level;
        spec.section.insulation = main.section.insulation;
        spec.points = pts.into_iter().map(p3).collect();
        self.add_mep_run(&spec)
    }
}

/// Structure bodies: (kind, id) and bodies.
type Bodies = (Vec<(&'static str, i64)>, Vec<Body>);

/// The room a transition takes: the larger of its two outlines over its whole length.
fn taper_body(t: &Taper, grow: f64) -> Convex {
    let area = |s: &Section| {
        let (w, h) = s.envelope().wh();
        w * h
    };
    let [(a, p0), (b, p1)] = t.ends;
    let s = if area(&a) >= area(&b) { a } else { b };
    let ring = s.envelope().grow(grow).outline_equal_area(24);
    Convex::segment(&ring, p0, p1, t.frame.side, t.frame.up)
}

/// Bodies of the network's runs and fittings with the run each belongs to; `only`: of one run.
fn run_bodies(net: &MepNetwork, only: Option<i64>) -> (Vec<i64>, Vec<Body>) {
    let mut a_runs = vec![];
    let mut a = vec![];
    for (run, p, s) in net.pieces.iter().chain(&net.fitting_pieces) {
        if only.is_some_and(|id| id != *run) {
            continue;
        }
        let ring = s.envelope().outline_equal_area(24);
        let samples = p.samples(4);
        let mut pieces = vec![];
        for w in samples.windows(2) {
            let ((p0, f), (p1, _)) = (w[0], w[1]);
            if (p1 - p0).len() > 1e-9 {
                pieces.push((Convex::segment(&ring, p0, p1, f.side, f.up), 1.0));
            }
        }
        a_runs.push(*run);
        a.push(Body::new(pieces));
    }
    for t in net.tapers.iter().filter(|t| only.is_none_or(|id| id == t.run)) {
        a_runs.push(t.run);
        a.push(Body::new(vec![(taper_body(t, 0.0), 1.0)]));
    }
    (a_runs, a)
}
/// Section outline in world coordinates.
pub type Contour = Vec<(f64, f64, f64)>;

fn dedup_pts(p: Vec<V3>) -> Vec<V3> {
    let mut out: Vec<V3> = Vec::with_capacity(p.len());
    for q in p {
        if out.last().is_none_or(|l| (q - *l).len() > 1e-9) {
            out.push(q);
        }
    }
    out
}

const PI_M: f64 = std::f64::consts::PI;
/// Joint bend between different sections from which an elbow is needed; run slopes give less, rad.
const CORNER_MIN_TURN: f64 = 5.0 * PI_M / 180.0;

/// Wall axis length: chord or arc (bulge = tan(θ/4)).
fn arc_len(a: V2, b: V2, bulge: f64) -> f64 {
    let c = (b - a).len();
    if bulge.abs() < 1e-12 || c < 1e-12 {
        return c;
    }
    let th = 4.0 * bulge.atan();
    (c / (2.0 * (th / 2.0).sin()) * th).abs()
}

/// Wall axis points: straight is its ends; an arc (bulge = tan(θ/4)) is 8 chords.
fn arc_points(a: V2, b: V2, bulge: f64) -> Vec<V2> {
    if bulge.abs() < 1e-12 {
        return vec![a, b];
    }
    let th = 4.0 * bulge.atan();
    let c = b - a;
    let l = c.len();
    let r = l / (2.0 * (th / 2.0).sin());
    let mid = (a + b) * 0.5;
    let n = v2(-c.y / l, c.x / l);
    let h = r * (th / 2.0).cos();
    let center = mid + n * h;
    let a0 = (a.y - center.y).atan2(a.x - center.x);
    (0..=8)
        .map(|k| {
            let t = a0 + th * k as f64 / 8.0;
            center + v2(r.abs() * t.cos(), r.abs() * t.sin())
        })
        .collect()
}

mod check;
mod edit;
mod follow;
mod inline;
mod ends;
pub(crate) use follow::step as follow_step;
pub(crate) use follow::note_problems;
pub use follow::{take_follow_problems, with_deferred_follow, with_held_runs, with_more_held_runs, FollowGhost, Torn};
mod fall;
pub use fall::MepFall;
mod line;
pub use line::MepScope;
mod manual;
mod reducer;
#[cfg(test)]
mod near_tests;
mod panel;
pub use panel::{with_end_z, with_size, JointAt, RunJoint, RunLimit, SizePlan, SizeTry};
mod plan_lines;
mod resize;
pub use resize::{MepLimit, MepSize};
mod split;
pub use split::{run_axis_length, NewSize};
pub use edit::{
    nearest_dn, run_slope_pct, start_z, with_dn, with_duct_shape, with_elevation, with_material,
    with_length, with_slope, DuctShape,
};
pub use ends::{end_heading, with_end_heading};
pub use check::{MepDeviceRow, MepIssue, MepRunFlow, MepSystemCheck};
/// The turn of a section (format 62): empty for the runs of older files, which keep their place.
pub(crate) fn migrate_roll(db: &Connection) -> Result<(), Error> {
    if !crate::schema::has_col(db, "mep_run", "roll")? {
        db.execute_batch("ALTER TABLE mep_run ADD COLUMN roll REAL")?;
    }
    Ok(())
}

pub(crate) use manual::{migrate as migrate_ports, prune_ports};
pub use manual::{
    routed_points, DeviceSpec, MepHit, MepSnapSet, Placed, PortLink, RouteEnd, RouteSpec,
};

mod autoroute;
mod route_sides;
#[cfg(test)]
mod route_sides_tests;
mod std_check;
mod std_fall;
mod std_repair;
pub use std_repair::MepRepair;
mod std_rules;
pub(crate) use std_rules::write_country;
pub use std_rules::{
    mep_country_for_lang, mep_std_profiles, MepProfile, StdProfile, StdRule, DRAIN_SLOPE,
    DRAIN_TURN, INS_COLD, INS_WARM, WATER_SPEED,
};
mod riser_join;
pub use ddc_geom::mep::duct_sizing;
mod build;
mod cable;
mod carrier;
pub use carrier::{cable_fill_limit, CableFill, CableFills};
mod circuit;
mod grouping;
pub use grouping::as_routed;
mod wires;
pub use wires::{bow as wire_bow, cable_mesh, CircuitWire, CABLE_DRAWN_R};
mod single_line;
pub use single_line::{Feeder, SingleLine};
pub use cable::{
    cable_log_csv, AmpTable, CableInput, CableRow, CableRules, Conductor, CurrentSource, Laying, LoadType,
    Standard, RuleFinding, MODEL_NOTE as CABLE_MODEL_NOTE, Sized as CableSized,
};
pub use autoroute::{Blocks as MepBlocks, Exit as MepExit, Stand as MepStand};
pub use autoroute::{LayoutPart, NetReq, Planned, PowerNeed, RouteFrom, RouteMetrics, VARIANTS};
pub use build::{Built, MepBuild, SysRef};
pub(crate) use circuit::{circuits_in, migrate as migrate_circuits, prune as prune_circuits, take_circuits};
pub use circuit::{
    auto_size, current_source, grouped_by_count, preview_rules, size_for_breaker, Circuit, CircuitDevice, CircuitIssue, CircuitKind, CircuitReport,
    CircuitSpec, CableTrace, PanelSchedule,
};

mod clash_bulk;
mod clash_set;
pub use clash_bulk::{clash_model_key, BulkMode, BulkReport, ClashGroup, ClashGroupKey, GroupSide, GIVE_WAY, SLEEVE_STEP};
pub(crate) use clash_set::{clash_begin, clash_gone, clash_track};
pub use clash_set::{
    is_mep, ClashFix, ClashHit, ClashInput, ClashItem, ClashMerge, ClashParams, ClashSide,
    ClashStatus, ElKey, CLASH_CATS, CLASH_CORE, clash_by_box, clash_cat_of,
};

#[cfg(test)]
mod manual_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod follow_tests;
#[cfg(test)]
mod inline_tests;
#[cfg(test)]
mod ends_tests;
#[cfg(test)]
mod autoroute_tests;
#[cfg(test)]
mod grouping_tests;
#[cfg(test)]
mod hvac_tests;
#[cfg(test)]
mod build_tests;
