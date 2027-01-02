// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Clashes between sets A × B: selection by category/level/list, hard and clearance clashes,
//! statuses kept between runs (the `clash_item` table is created on first use and the schema
//! version does not change; statuses are check data and are not written to the edit journal),
//! and quick route fixes. Statuses are stored per check (`ClashParams::test_key`) and pair;
//! deleting an element deletes its pairs (triggers), so a reissued id does not inherit another
//! element's status, and undoing the deletion restores them (`clash_gone`).

use std::collections::{BTreeMap, HashMap, HashSet};

use ddc_geom::math::{v2, v3};
use ddc_geom::mep::clash::{Aabb, Body, Bvh, Convex};
use ddc_geom::mep::Domain;
use rusqlite::{params, types::Value, Connection, OptionalExtension};

use crate::links;
use crate::footings::StripLine;
use crate::member_cross::{joined, Axis};
use crate::ops::Inv;
use crate::walls::OpeningSpec;
use crate::{Error, Model};

use super::{MepNetwork, RunSpec};

/// Selection categories: MEP runs and structures.
pub const CLASH_CATS: [&str; 15] = [
    "duct", "pipe", "tray", "conduit", "wall", "slab", "column", "beam", "brace", "footing", "stair",
    "railing", "roof", "ceiling", "comp",
];

/// The first categories are the ones a new check starts with; the rest are picked on purpose.
pub const CLASH_CORE: usize = 8;

/// The category a kind of element is checked under: strips and rafts are footings.
pub fn clash_cat_of(kind: &str) -> &str {
    match kind {
        "strip_footing" | "raft" => "footing",
        k => k,
    }
}

/// Categories whose body is the mesh of the element, not a set of convex pieces.
fn is_mesh_kind(kind: &str) -> bool {
    matches!(
        clash_cat_of(kind),
        "brace" | "footing" | "stair" | "railing" | "roof" | "ceiling" | "comp"
    )
}

/// The hit of a pair with one of these is measured by the box of the overlap, not by its volume.
pub fn clash_by_box(a: &ElKey, b: &ElKey) -> bool {
    is_mesh_kind(&a.0) || is_mesh_kind(&b.0)
}

/// The surface of an element that is a mesh. Family bodies share one mesh per type and are placed
/// when a pair asks for them.
enum Surface {
    World(links::Body),
    Placed(std::sync::Arc<ddc_geom::mesh::Mesh>, crate::components::CompInstance),
}

impl Surface {
    fn world(&self) -> std::borrow::Cow<'_, links::Body> {
        match self {
            Surface::World(b) => std::borrow::Cow::Borrowed(b),
            Surface::Placed(m, i) => std::borrow::Cow::Owned(links::Body {
                pos: m.positions.iter().map(|p| <[f64; 3]>::from(i.apply((p.x, p.y, p.z)))).collect(),
                tri: m.triangles.clone(),
            }),
        }
    }
}

/// Element: (category, id in its own table).
pub type ElKey = (String, i64);

/// A network run (not a structure).
pub fn is_mep(kind: &str) -> bool {
    matches!(kind, "duct" | "pipe" | "tray" | "conduit")
}

/// Element tables whose extents come from their own geometry, not from `structure_bodies`.
pub fn is_body(kind: &str) -> bool {
    matches!(
        kind,
        "opening" | "curtain_wall" | "comp" | "roof" | "ceiling" | "stair" | "railing" | "mesh" | "mass" | "solid"
    ) || is_struct(kind)
}

/// Kinds of `struct_meshes` with a body of their own; an isolated footing is named by its table too.
fn is_struct(kind: &str) -> bool {
    matches!(kind, "brace" | "footing" | "iso_footing" | "strip_footing" | "raft")
}

pub(crate) fn cat_of(d: Domain) -> &'static str {
    match d {
        Domain::Duct => "duct",
        Domain::Pipe => "pipe",
        Domain::CableTray => "tray",
        Domain::Conduit => "conduit",
    }
}

fn mesh_body(m: ddc_geom::mesh::Mesh) -> links::Body {
    links::Body { pos: m.positions.iter().map(|p| [p.x, p.y, p.z]).collect(), tri: m.triangles }
}

/// Work stopped by the cancel token of its thread.
fn go_on() -> Result<(), Error> {
    if ddc_geom::cancel::requested() {
        return Err(Error::Cancelled);
    }
    Ok(())
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

/// One side of a check. An empty category list selects nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClashSide {
    pub cats: Vec<String>,
    pub level: Option<i64>,
    /// Only these elements (selection in the model).
    pub only: Option<Vec<ElKey>>,
}

impl ClashSide {
    pub fn cats(c: &[&str]) -> Self {
        ClashSide {
            cats: c.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }
    fn takes(&self, kind: &str, id: i64, level: Option<i64>) -> bool {
        self.cats.iter().any(|c| c == clash_cat_of(kind))
            && self.level.is_none_or(|l| level == Some(l))
            && self
                .only
                .as_ref()
                .is_none_or(|o| o.iter().any(|(k, i)| k == kind && *i == id))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClashParams {
    pub a: ClashSide,
    pub b: ClashSide,
    /// Meters: with `clearance`, the required gap around runs; otherwise an intersection smaller
    /// than a cube of side `tolerance` is ignored.
    pub tolerance: f64,
    pub clearance: bool,
}

impl ClashParams {
    /// Structures against each other (column in a wall, wall overlap at a joint): one check for
    /// the `clashes` rule and the clash tool with the same sets, so the counts match.
    pub fn structure() -> Self {
        ClashParams {
            a: ClashSide::cats(&["wall", "column"]),
            b: ClashSide::cats(&["wall", "column"]),
            ..ClashParams::default()
        }
    }

    /// Check key (sets, mode, tolerance): "Resolved" is set only on pairs of the same check.
    pub fn test_key(&self) -> String {
        let side = |s: &ClashSide| {
            let mut c = s.cats.clone();
            c.sort();
            let only = s.only.as_ref().map_or(String::new(), |o| {
                let mut o = o.clone();
                o.sort();
                let t: Vec<String> = o.iter().map(|(k, i)| format!("{k}{i}")).collect();
                format!("#{:016x}", crate::fnv1a(t.join(",").as_bytes()))
            });
            let l = s.level.map_or("*".to_string(), |l| l.to_string());
            format!("{}@{l}{only}", c.join(","))
        };
        format!(
            "{}|{}|{}{:.1}",
            side(&self.a),
            side(&self.b),
            if self.clearance { "c" } else { "h" },
            self.tolerance * 1000.0
        )
    }
}

/// Body of each picked run of `net`, section inflated by `grow`.
pub(super) fn net_bodies(net: &MepNetwork, grow: f64, pick: impl Fn(i64) -> bool) -> Vec<(i64, Body)> {
    let mut by: BTreeMap<i64, Vec<(Convex, f64)>> = BTreeMap::new();
    for (run, piece, s) in net.pieces.iter().chain(&net.fitting_pieces) {
        if !pick(*run) {
            continue;
        }
        // the clearance is an outline offset (rectangle wider and taller by 2·grow), not a scale
        let ring = s.envelope().grow(grow.max(0.0)).outline_equal_area(24);
        let samples = piece.samples(4);
        for w in samples.windows(2) {
            let ((p0, f), (p1, _)) = (w[0], w[1]);
            if (p1 - p0).len() > 1e-9 {
                by.entry(*run).or_default().push((Convex::segment(&ring, p0, p1, f.side, f.up), 1.0));
            }
        }
    }
    for t in net.tapers.iter().filter(|t| pick(t.run)) {
        by.entry(t.run).or_default().push((super::taper_body(t, grow.max(0.0)), 1.0));
    }
    by.into_iter().map(|(r, p)| (r, Body::new(p))).collect()
}

/// Bodies of both sides, ready for computation without model access (can run on a thread).
pub struct ClashInput {
    a: Vec<(ElKey, Body)>,
    b: Vec<(ElKey, Body)>,
    min_volume: f64,
    levels: HashMap<ElKey, Option<i64>>,
    test: String,
    /// Wall axes (ax, ay, bx, by) and thickness: an overlap at a junction is not a clash.
    walls: HashMap<i64, ([f64; 4], f64)>,
    /// Straight walls with an end on another wall of their level: they cross as an X junction.
    tied: HashSet<i64>,
    /// Wall pairs (lower id first) joined by hand: their overlap is the join.
    joined: HashSet<(i64, i64)>,
    /// Elements that are meshes (braces, footings, stairs, railings, roofs, ceilings, family
    /// bodies): a pair with one of them is tested by its surface. Columns and beams are here for
    /// such pairs: their convex body is only the box around them.
    meshes: HashMap<ElKey, Surface>,
    /// Pairs (lower key first) that go into each other by design: a family body and its host or
    /// the run at its connection, a railing and its stair.
    by_design: HashSet<(ElKey, ElKey)>,
    /// (roof, wall attached to it) -> how deep the wall reaches in by its construction, m.
    own_roof: HashMap<(ElKey, ElKey), f64>,
    /// Strip footings in plan: strips that meet or cross are one body in concrete.
    strips: HashMap<i64, StripLine>,
    /// Axes of columns, beams and braces: a brace that ends on a member or crosses its twin is joined.
    axes: HashMap<ElKey, Axis>,
    /// How deep a surface has to go in, m.
    contact: f64,
}

/// L/T junction: an end of one wall lies inside the other (on its axis, give or take half its
/// thickness) and the intersection stays within the junction square (thickness by thickness).
/// An overlap beyond the junction or a crossing without abutment is a clash.
fn wall_joint(a: ([f64; 4], f64), b: ([f64; 4], f64), lo: [f64; 3], hi: [f64; 3]) -> bool {
    const EPS: f64 = 1e-6;
    let t = a.1.max(b.1);
    if hi[0] - lo[0] > t + EPS || hi[1] - lo[1] > t + EPS {
        return false;
    }
    let c = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
    let ends = |w: [f64; 4]| [(w[0], w[1]), (w[2], w[3])];
    let near = |p: (f64, f64)| ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt() <= t + EPS;
    ends(a.0).into_iter().any(|p| near(p) && inside(p, b))
        || ends(b.0).into_iter().any(|p| near(p) && inside(p, a))
}

/// Point `p` lies on the axis of wall `w` within half its thickness (at least 1 mm).
fn inside(p: (f64, f64), w: ([f64; 4], f64)) -> bool {
    let w0 = w.0;
    let (dx, dy) = (w0[2] - w0[0], w0[3] - w0[1]);
    let l2 = dx * dx + dy * dy;
    if l2 < 1e-12 {
        return false;
    }
    let s = (((p.0 - w0[0]) * dx + (p.1 - w0[1]) * dy) / l2).clamp(0.0, 1.0);
    let (qx, qy) = (w0[0] + s * dx - p.0, w0[1] + s * dy - p.1);
    (qx * qx + qy * qy).sqrt() <= (w.1 / 2.0).max(1e-3)
}

/// X junction: the axes cross inside both walls at a clear angle and the intersection stays
/// within the crossing square around that point, as the plan join cleans it.
fn wall_cross(a: ([f64; 4], f64), b: ([f64; 4], f64), lo: [f64; 3], hi: [f64; 3]) -> bool {
    const EPS: f64 = 1e-6;
    let (p, r) = ((a.0[0], a.0[1]), (a.0[2] - a.0[0], a.0[3] - a.0[1]));
    let (q, s) = ((b.0[0], b.0[1]), (b.0[2] - b.0[0], b.0[3] - b.0[1]));
    let (lr, ls) = (r.0.hypot(r.1), s.0.hypot(s.1));
    if lr < EPS || ls < EPS {
        return false;
    }
    let den = r.0 * s.1 - r.1 * s.0;
    let sin = (den / (lr * ls)).abs();
    // walls along each other overlap along their length, not at a crossing
    if sin < 0.2 {
        return false;
    }
    let w = (q.0 - p.0, q.1 - p.1);
    let (t, u) = ((w.0 * s.1 - w.1 * s.0) / den, (w.0 * r.1 - w.1 * r.0) / den);
    if !(0.0..=1.0).contains(&t) || !(0.0..=1.0).contains(&u) {
        return false;
    }
    let x = (p.0 + t * r.0, p.1 + t * r.1);
    let reach = (a.1 + b.1) / sin + EPS;
    let c = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
    hi[0] - lo[0] <= reach && hi[1] - lo[1] <= reach && (c.0 - x.0).hypot(c.1 - x.1) <= reach / 2.0
}

/// Straight walls with an end inside another wall of the same level (a grid of 4 m cells keeps
/// it near linear on big models).
fn tied_walls(walls: &[(i64, i64, [f64; 4], f64)]) -> HashSet<i64> {
    const CELL: f64 = 4.0;
    let key = |x: f64, y: f64| ((x / CELL).floor() as i64, (y / CELL).floor() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    for (i, (_, lv, ax, t)) in walls.iter().enumerate() {
        let pad = t / 2.0 + 1e-3;
        let (x0, y0) = key(ax[0].min(ax[2]) - pad, ax[1].min(ax[3]) - pad);
        let (x1, y1) = key(ax[0].max(ax[2]) + pad, ax[1].max(ax[3]) + pad);
        // a wall longer than 400 m stays out of the grid rather than fill it
        if (x1 - x0 + 1) * (y1 - y0 + 1) > 10_000 {
            continue;
        }
        for gx in x0..=x1 {
            for gy in y0..=y1 {
                grid.entry((*lv, gx, gy)).or_default().push(i);
            }
        }
    }
    let mut out = HashSet::new();
    for (i, (id, lv, ax, _)) in walls.iter().enumerate() {
        for p in [(ax[0], ax[1]), (ax[2], ax[3])] {
            let (gx, gy) = key(p.0, p.1);
            let hit = grid.get(&(*lv, gx, gy)).is_some_and(|c| {
                c.iter().any(|&j| j != i && inside(p, (walls[j].2, walls[j].3)))
            });
            if hit {
                out.insert(*id);
                break;
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClashHit {
    pub a: ElKey,
    pub b: ElKey,
    pub volume: f64,
    /// Extents of the intersection itself.
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    pub level: Option<i64>,
}

impl ClashHit {
    pub fn at(&self) -> [f64; 3] {
        std::array::from_fn(|i| (self.lo[i] + self.hi[i]) / 2.0)
    }
}

impl ClashInput {
    /// Every element of side `a` as triangles in the world.
    pub(crate) fn soups(&self) -> Vec<(ElKey, Vec<[ddc_geom::math::V3; 3]>)> {
        self.a
            .iter()
            .map(|(k, body)| {
                let tris = match self.meshes.get(k) {
                    Some(s) => {
                        let w = s.world();
                        let p = |i: u32| {
                            let q = w.pos[i as usize];
                            ddc_geom::math::v3(q[0], q[1], q[2])
                        };
                        w.tri.iter().map(|t| [p(t[0]), p(t[1]), p(t[2])]).collect()
                    }
                    None => body.triangles(),
                };
                (k.clone(), tris)
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.a.len()
    }
    pub fn is_empty(&self) -> bool {
        self.a.is_empty()
    }
    /// Check key for `clash_merge`.
    pub fn test(&self) -> &str {
        &self.test
    }

    fn strip_pair(&self, x: &ElKey, y: &ElKey) -> Option<(&StripLine, &StripLine)> {
        let of = |k: &ElKey| (k.0 == "strip_footing").then(|| self.strips.get(&k.1)).flatten();
        Some((of(x)?, of(y)?))
    }

    /// The box of the overlap of a pair of which at least one is a mesh.
    fn mesh_overlap(&self, ma: Option<&links::Body>, ba: &Body, mb: Option<&links::Body>, bb: &Body) -> Option<Aabb> {
        let at = |p: [f64; 3]| v3(p[0], p[1], p[2]);
        let (mesh, solid) = match (ma, mb) {
            (Some(x), Some(y)) => {
                let one = std::slice::from_ref;
                let h = *links::clash_deep(one(x), one(y), self.contact, 1).first()?;
                return Some(Aabb { min: at(h.min), max: at(h.max) });
            }
            (Some(m), None) => (m, bb),
            (None, Some(m)) => (m, ba),
            (None, None) => return None,
        };
        let holds = |p: &ddc_geom::math::V3| mesh.holds([p.x, p.y, p.z]);
        let tris: Vec<_> = mesh.tris().map(|t| t.map(at)).collect();
        match solid.surface_inside(&tris, self.contact) {
            // the corners of the solid that lie in the mesh complete the box
            Some(o) => Some(solid.corners().filter(holds).fold(o, |b, p| b.union(&Aabb { min: p, max: p }))),
            None => solid.inner_points().iter().any(holds).then_some(solid.aabb),
        }
    }

    /// Computation; `progress(done, total)` returning `false` aborts (the result is partial). It
    /// counts the elements of the larger side: one raft against a building is not one long step.
    pub fn run(&self, progress: &dyn Fn(usize, usize) -> bool) -> Vec<ClashHit> {
        self.run_of(&self.a, &self.b, progress)
    }

    /// What `body`, standing as element `key`, would meet on side B.
    pub(super) fn met_by(&self, key: &ElKey, body: Body) -> HashSet<ElKey> {
        let hits = self.run_of(&[(key.clone(), body)], &self.b, &|_, _| true);
        hits.into_iter().map(|h| if h.a == *key { h.b } else { h.a }).collect()
    }

    /// The body of `key` on side B changed.
    pub(super) fn replace(&mut self, key: &ElKey, body: Body) {
        if let Some(x) = self.b.iter_mut().find(|x| x.0 == *key) {
            x.1 = body;
        }
    }

    fn run_of(&self, a: &[(ElKey, Body)], b: &[(ElKey, Body)], progress: &dyn Fn(usize, usize) -> bool) -> Vec<ClashHit> {
        // pairs between two looks at `progress`
        const LOOK: usize = 64;
        // bodies of families kept placed on the smaller side
        const KEEP: usize = 256;
        let (outer, inner) = if a.len() >= b.len() { (a, b) } else { (b, a) };
        let tree = Bvh::build(&inner.iter().map(|x| x.1.aabb).collect::<Vec<_>>());
        let placed: Vec<std::cell::OnceCell<_>> = inner.iter().take(KEEP).map(|_| std::cell::OnceCell::new()).collect();
        let surface = |k: &ElKey| self.meshes.get(k).map(Surface::world);
        let mut looked = 0;
        let (mut out, mut cand) = (vec![], vec![]);
        let mut seen: HashSet<(ElKey, ElKey)> = HashSet::new();
        'all: for (i, (ka, ba)) in outer.iter().enumerate() {
            if !progress(i, outer.len()) {
                break;
            }
            let own = std::cell::OnceCell::new();
            cand.clear();
            tree.query(&ba.aabb, &mut cand);
            cand.sort_unstable();
            for &j in &cand {
                let (kb, bb) = &inner[j];
                looked += 1;
                if looked % LOOK == 0 && !progress(i, outer.len()) {
                    break 'all;
                }
                if ka == kb {
                    continue;
                }
                // a pair from A∩B occurs twice: run the narrow phase once
                let (x, y) = if ka <= kb { (ka, kb) } else { (kb, ka) };
                if !seen.insert((x.clone(), y.clone())) {
                    continue;
                }
                let meshed = clash_by_box(x, y);
                if meshed {
                    if self.by_design.contains(&(x.clone(), y.clone())) {
                        continue;
                    }
                    if let (Some(p), Some(q)) = (self.axes.get(x), self.axes.get(y)) {
                        if joined(p, q) {
                            continue;
                        }
                    }
                    if let Some((p, q)) = self.strip_pair(x, y) {
                        if p.meets(q) {
                            continue;
                        }
                    }
                }
                let (v, bounds) = if meshed {
                    let ma = own.get_or_init(|| surface(ka)).as_deref();
                    let fresh;
                    let mb = match placed.get(j) {
                        Some(c) => c.get_or_init(|| surface(kb)).as_deref(),
                        None => {
                            fresh = surface(kb);
                            fresh.as_deref()
                        }
                    };
                    // a wall under its own roof: only what is deeper than the join is a clash
                    if let Some(depth) = self.own_roof.get(&(x.clone(), y.clone())) {
                        let raised = |m: Option<&links::Body>| {
                            m.map(|m| links::Body {
                                pos: m.pos.iter().map(|p| [p[0], p[1], p[2] + depth + self.contact]).collect(),
                                tri: m.tri.clone(),
                            })
                        };
                        let (ra, rb) = (raised(ma), raised(mb));
                        if self.mesh_overlap(ra.as_ref(), ba, rb.as_ref(), bb).is_none() {
                            continue;
                        }
                    }
                    let trimmed = || self.strip_pair(x, y).and_then(|(p, q)| p.overlap(q, self.contact));
                    match self.mesh_overlap(ma, ba, mb, bb).or_else(trimmed) {
                        Some(o) => {
                            let d = o.max - o.min;
                            ((d.x * d.y * d.z).max(1e-12), Some(o))
                        }
                        None => (0.0, None),
                    }
                } else {
                    ba.intersection_bounds(bb)
                };
                let Some(bx) = bounds.filter(|_| meshed || v > self.min_volume) else {
                    continue;
                };
                let (lo, hi) = ([bx.min.x, bx.min.y, bx.min.z], [bx.max.x, bx.max.y, bx.max.z]);
                if x.0 == "wall" && y.0 == "wall" {
                    if self.joined.contains(&(x.1.min(y.1), x.1.max(y.1))) {
                        continue;
                    }
                    if let (Some(&wa), Some(&wb)) = (self.walls.get(&x.1), self.walls.get(&y.1)) {
                        let tied = self.tied.contains(&x.1) && self.tied.contains(&y.1);
                        if wall_joint(wa, wb, lo, hi) || (tied && wall_cross(wa, wb, lo, hi)) {
                            continue;
                        }
                    }
                }
                let level = self
                    .levels
                    .get(x)
                    .copied()
                    .flatten()
                    .or_else(|| self.levels.get(y).copied().flatten());
                out.push(ClashHit {
                    a: x.clone(),
                    b: y.clone(),
                    volume: v,
                    lo,
                    hi,
                    level,
                });
            }
        }
        progress(outer.len(), outer.len());
        out.sort_by(|p, q| (&p.a, &p.b).cmp(&(&q.a, &q.b)));
        out
    }
}

/// State of a pair between runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClashStatus {
    New,
    Active,
    Reviewed,
    Resolved,
    Approved,
}

impl ClashStatus {
    pub const ALL: [ClashStatus; 5] = [
        ClashStatus::New,
        ClashStatus::Active,
        ClashStatus::Reviewed,
        ClashStatus::Resolved,
        ClashStatus::Approved,
    ];
    pub fn name(self) -> &'static str {
        match self {
            ClashStatus::New => "new",
            ClashStatus::Active => "active",
            ClashStatus::Reviewed => "reviewed",
            ClashStatus::Resolved => "resolved",
            ClashStatus::Approved => "approved",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.name() == s)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClashItem {
    /// Check key (`ClashParams::test_key`).
    pub test: String,
    pub a: ElKey,
    pub b: ElKey,
    pub status: ClashStatus,
    pub comment: String,
    pub volume: f64,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    pub level: Option<i64>,
    /// Found in the last run.
    pub present: bool,
    pub first_run: i64,
    pub last_run: i64,
}

impl ClashItem {
    pub fn at(&self) -> [f64; 3] {
        std::array::from_fn(|i| (self.lo[i] + self.hi[i]) / 2.0)
    }
}

/// Result of merging a run with the stored statuses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClashMerge {
    pub run: i64,
    pub new: usize,
    pub still: usize,
    pub resolved: usize,
}

/// Clash fix: applied as one model operation (one undo).
#[derive(Clone, Debug, PartialEq)]
pub enum ClashFix {
    Reroute {
        run: i64,
        spec: RunSpec,
    },
    Opening {
        wall: i64,
        spec: OpeningSpec,
    },
    SlabHole {
        slab: i64,
        outer: Vec<(f64, f64)>,
        holes: Vec<Vec<(f64, f64)>>,
    },
    /// Every crossing of a group (same system x same element type), planned on apply.
    Bulk {
        key: super::ClashGroupKey,
        mode: super::BulkMode,
        gap: f64,
    },
}

const DDL: &str = "CREATE TABLE IF NOT EXISTS clash_item(test TEXT NOT NULL, \
    ka TEXT NOT NULL, ia INTEGER NOT NULL, kb TEXT NOT NULL, ib INTEGER NOT NULL, \
    status TEXT NOT NULL, comment TEXT NOT NULL DEFAULT '', volume REAL NOT NULL DEFAULT 0, \
    lx REAL NOT NULL, ly REAL NOT NULL, lz REAL NOT NULL, hx REAL NOT NULL, hy REAL NOT NULL, \
    hz REAL NOT NULL, level INTEGER, present INTEGER NOT NULL DEFAULT 1, \
    first_run INTEGER NOT NULL, last_run INTEGER NOT NULL, PRIMARY KEY(test, ka, ia, kb, ib))";

/// Pair columns in the deletion snapshot.
const ITEM_COLS: &str = "test,ka,ia,kb,ib,status,comment,volume,lx,ly,lz,hx,hy,hz,level,present,\
    first_run,last_run";

fn gone_trigger() -> String {
    let old = ITEM_COLS
        .split(',')
        .map(|c| format!("OLD.{c}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "CREATE TEMP TRIGGER IF NOT EXISTS ddc_clash_gone_d AFTER DELETE ON main.clash_item \
         BEGIN INSERT INTO ddc_clash_gone({ITEM_COLS}) VALUES ({old}); END;"
    )
}

/// Temporary per-connection table of snapshots of deleted pairs. `clash_item` itself appears on
/// first use, at which point the trigger installs `clash_table`.
pub(crate) fn clash_track(db: &Connection) -> Result<(), Error> {
    db.execute_batch(&format!(
        "CREATE TEMP TABLE IF NOT EXISTS ddc_clash_gone({ITEM_COLS});"
    ))?;
    let has: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE type='table' AND name='clash_item')",
        [],
        |r| r.get(0),
    )?;
    if has {
        db.execute_batch(&gone_trigger())?;
    }
    Ok(())
}

/// Before an operation: no snapshots (check runs and undo also write here; it does not matter).
pub(crate) fn clash_begin(db: &Connection) -> Result<(), Error> {
    db.prepare_cached("DELETE FROM ddc_clash_gone")?
        .execute([])?;
    Ok(())
}

/// Pairs removed during the operation: undo reinserts them.
pub(crate) fn clash_gone(db: &Connection, mut inv: Inv) -> Result<Inv, Error> {
    let n = ITEM_COLS.split(',').count();
    let rows: Vec<Vec<Value>> = db
        .prepare_cached(&format!(
            "SELECT {ITEM_COLS} FROM ddc_clash_gone ORDER BY rowid"
        ))?
        .query_map([], |r| {
            (0..n)
                .map(|i| r.get::<_, Value>(i))
                .collect::<rusqlite::Result<Vec<Value>>>()
        })?
        .collect::<rusqlite::Result<_>>()?;
    if rows.is_empty() {
        return Ok(inv);
    }
    let ph = (1..=n)
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!("INSERT OR REPLACE INTO clash_item({ITEM_COLS}) VALUES ({ph})");
    for v in rows {
        inv = inv.sql(&sql, v);
    }
    Ok(inv)
}

/// Element table and the pair categories it holds.
const HOSTS: [(&str, &str); 14] = [
    ("wall", "'wall'"),
    ("slab", "'slab'"),
    ("col", "'column'"),
    ("beam", "'beam'"),
    ("mep_run", "'duct','pipe','tray','conduit'"),
    ("brace", "'brace'"),
    ("iso_footing", "'footing'"),
    ("strip_footing", "'strip_footing'"),
    ("raft", "'raft'"),
    ("stair", "'stair'"),
    ("railing", "'railing'"),
    ("roof", "'roof'"),
    ("ceiling", "'ceiling'"),
    ("comp", "'comp'"),
];

/// Deleting an element (and undoing its creation) deletes its pairs: ids are reused.
fn cascade_ddl() -> String {
    HOSTS
        .iter()
        .map(|(t, ks)| {
            format!(
                "CREATE TRIGGER IF NOT EXISTS clash_item_{t}_del AFTER DELETE ON {t} BEGIN \
                 DELETE FROM clash_item WHERE (ka IN ({ks}) AND ia=OLD.id) \
                 OR (kb IN ({ks}) AND ib=OLD.id); END;"
            )
        })
        .collect()
}

/// SQL condition "element (k, i) exists".
fn exists_sql(k: &str, i: &str) -> String {
    let arms: String = HOSTS
        .iter()
        .map(|(t, ks)| format!(" WHEN {k} IN ({ks}) THEN EXISTS(SELECT 1 FROM {t} WHERE id={i})"))
        .collect();
    format!("(CASE{arms} ELSE 0 END)")
}

fn key_order(a: &ElKey, b: &ElKey) -> (ElKey, ElKey) {
    if a <= b {
        (a.clone(), b.clone())
    } else {
        (b.clone(), a.clone())
    }
}

impl Model {
    /// Bodies of the selected sides. The clearance inflates run sections (side A or, if it has
    /// no runs, side B). Long on a big model: it stops at the cancel token of its thread and tells
    /// `with_ticks` how many bodies are ready.
    pub fn clash_input(&self, p: &ClashParams) -> Result<ClashInput, Error> {
        if !(p.tolerance.is_finite() && p.tolerance >= 0.0) {
            return invalid("clash: tolerance must be >= 0");
        }
        let has_mep = |s: &ClashSide| s.cats.iter().any(|c| is_mep(c));
        if p.clearance && p.tolerance > 0.0 && !has_mep(&p.a) && !has_mep(&p.b) {
            return invalid("clash: clearance needs ducts, pipes, trays or conduits in a set");
        }
        let (da, db) = match (p.clearance, has_mep(&p.a)) {
            (false, _) => (0.0, 0.0),
            (true, true) => (p.tolerance, 0.0),
            (true, false) => (0.0, p.tolerance),
        };
        let mut levels: HashMap<ElKey, Option<i64>> = HashMap::new();
        let (mut a, mut b) = (vec![], vec![]);
        let want_mep = [&p.a, &p.b]
            .iter()
            .any(|s| s.cats.iter().any(|c| is_mep(c)));
        let core = |c: &String| CLASH_CATS[..CLASH_CORE].contains(&c.as_str()) && !is_mep(c);
        let want_str = [&p.a, &p.b].iter().any(|s| s.cats.iter().any(core));
        let want_mesh = [&p.a, &p.b].iter().any(|s| s.cats.iter().any(|c| is_mesh_kind(c)));
        let asked = |cat: &str| [&p.a, &p.b].iter().any(|s| s.cats.iter().any(|c| c == cat));
        let mut meshes: HashMap<ElKey, Surface> = HashMap::new();
        if want_mep {
            let meta: HashMap<i64, (&'static str, i64)> = {
                let mut st = self.db.prepare("SELECT id, domain, level FROM mep_run")?;
                let rows = st.query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })?;
                let mut m = HashMap::new();
                for x in rows {
                    let (id, d, l) = x?;
                    if let Some(d) = Domain::parse(&d) {
                        m.insert(id, (cat_of(d), l));
                    }
                }
                m
            };
            for (da_, side_is_a) in [(da, true), (db, false)] {
                let side = if side_is_a { &p.a } else { &p.b };
                if !side.cats.iter().any(|c| is_mep(c)) {
                    continue;
                }
                go_on()?;
                let runs = self.run_bodies(da_, |id| {
                    meta.get(&id)
                        .is_some_and(|(k, l)| side.takes(k, id, Some(*l)))
                })?;
                for (id, body) in runs {
                    let (k, l) = meta[&id];
                    let key = (k.to_string(), id);
                    go_on()?;
                    levels.insert(key.clone(), Some(l));
                    let dst = if side_is_a { &mut a } else { &mut b };
                    dst.push((key, body));
                }
            }
        }
        if want_str {
            let lv = self.structure_levels()?;
            let (ids, bodies) = self.structure_bodies()?;
            for ((kind, id), body) in ids.into_iter().zip(bodies) {
                let key = (kind.to_string(), id);
                let l = lv.get(&key).copied();
                levels.insert(key.clone(), l);
                if p.a.takes(kind, id, l) {
                    a.push((key.clone(), body.clone()));
                }
                if p.b.takes(kind, id, l) {
                    b.push((key, body));
                }
            }
        }
        let mut axes: HashMap<ElKey, Axis> = HashMap::new();
        if want_mesh {
            for (key, level, aabb, surface) in self.mesh_elements(&[&p.a, &p.b])? {
                let body = Body::boxed(aabb);
                levels.insert(key.clone(), level);
                meshes.insert(key.clone(), surface);
                if p.a.takes(&key.0, key.1, level) {
                    a.push((key.clone(), body.clone()));
                }
                if p.b.takes(&key.0, key.1, level) {
                    b.push((key, body));
                }
            }
            if [&p.a, &p.b].iter().any(|s| s.cats.iter().any(|c| c == "column" || c == "beam")) {
                for b in &self.struct_build()?.members {
                    go_on()?;
                    let key = (b.kind.to_string(), b.id);
                    let l = levels.get(&key).copied().flatten();
                    if levels.contains_key(&key) && [&p.a, &p.b].iter().any(|s| s.takes(b.kind, b.id, l)) {
                        meshes.insert(key, Surface::World(mesh_body(b.m.mesh())));
                    }
                }
            }
            if [&p.a, &p.b].iter().any(|s| s.cats.iter().any(|c| c == "brace")) {
                for ((k, id), ax) in self.member_axes()? {
                    axes.insert((k.to_string(), id), ax);
                }
            }
        }
        Ok(ClashInput {
            a,
            b,
            meshes,
            axes,
            by_design: self.by_design(&[&p.a, &p.b])?,
            own_roof: if asked("wall") && asked("roof") {
                let of = crate::roofs::own_wall_depths(&self.db)?;
                of.into_iter().map(|((r, w), d)| (key_order(&("roof".to_string(), r), &("wall".to_string(), w)), d)).collect()
            } else {
                HashMap::new()
            },
            strips: if asked("footing") { crate::footings::strip_lines(&self.db)? } else { HashMap::new() },
            // a clearance is in the sections of the runs already
            contact: if p.clearance { 0.001 } else { p.tolerance.max(0.001) },
            // openings are pieces with sign −1: passing through a sleeve yields ±1e-17 noise, not a clash
            min_volume: if p.clearance {
                1e-9
            } else {
                p.tolerance.powi(3).max(1e-9)
            },
            levels,
            test: p.test_key(),
            walls: if want_str { self.wall_axes()? } else { HashMap::new() },
            tied: if want_str { self.tied_walls()? } else { HashSet::new() },
            joined: if want_str { self.joined_walls()? } else { HashSet::new() },
        })
    }

    /// Elements of the sides whose body is a mesh: (key, level, box, surface).
    fn mesh_elements(&self, sides: &[&ClashSide]) -> Result<Vec<(ElKey, Option<i64>, Aabb, Surface)>, Error> {
        let mut out: Vec<(ElKey, Option<i64>, Aabb, Surface)> = vec![];
        // kind -> level of every element a side takes
        let mut wanted: BTreeMap<&str, BTreeMap<i64, i64>> = BTreeMap::new();
        for (table, _) in HOSTS {
            let kind = if table == "iso_footing" { "footing" } else { table };
            let asked = is_mesh_kind(kind) && sides.iter().any(|s| s.cats.iter().any(|c| c == clash_cat_of(kind)));
            if !asked || !crate::mesh_edit::has_table(&self.db, table)? {
                continue;
            }
            let mut st = self.db.prepare(&format!("SELECT id, level FROM {table}"))?;
            for x in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
                let (id, l) = x?;
                if sides.iter().any(|s| s.takes(kind, id, Some(l))) {
                    wanted.entry(kind).or_default().insert(id, l);
                }
            }
        }
        let total: usize = wanted.values().map(BTreeMap::len).sum();
        let tick = crate::tick::current();
        let mut done = 0;
        let mut told = move |n: usize| {
            done += n;
            if let Some(t) = &tick {
                t("clash", done as u64, total as u64);
            }
            go_on()
        };
        told(0)?;
        let mut world = |kind: &str, id: i64, level: i64, meshes: &[ddc_geom::mesh::Mesh]| {
            let m = ddc_geom::mep::merge(meshes);
            if !m.triangles.is_empty() {
                let aabb = Aabb::of(m.positions.iter().copied());
                out.push(((kind.to_string(), id), Some(level), aabb, Surface::World(mesh_body(m))));
            }
            told(1)
        };
        if wanted.keys().any(|k| is_struct(k)) {
            let mut on = wanted.iter().filter(|(k, _)| is_struct(k)).flat_map(|(_, w)| w.values().copied());
            let first = on.next();
            let level = first.filter(|l| on.all(|x| x == *l));
            for (kind, id, mesh) in self.struct_meshes(level)? {
                if let Some(l) = wanted.get(kind).and_then(|w| w.get(&id)) {
                    world(kind, id, *l, std::slice::from_ref(&mesh))?;
                }
            }
        }
        // an element whose body cannot be built is left out, as in the views
        for kind in ["stair", "railing", "roof", "ceiling"] {
            for (&id, &l) in wanted.get(kind).into_iter().flatten() {
                let meshes: Vec<ddc_geom::mesh::Mesh> = match kind {
                    "stair" => self.stair_meshes(id).unwrap_or_default(),
                    "railing" => self.railing_meshes(id).unwrap_or_default(),
                    "roof" => self.roof_mesh(id).into_iter().collect(),
                    _ => self.ceiling_mesh(id).into_iter().collect(),
                };
                world(kind, id, l, &meshes)?;
            }
        }
        if let Some(comps) = wanted.get("comp") {
            let ids: HashSet<i64> = comps.keys().copied().collect();
            let scene = self.component_scene_of(ddc_geom::component::Lod::Fine, &ids)?;
            go_on()?;
            let own: Vec<Option<Aabb>> = scene
                .meshes
                .iter()
                .map(|m| (!m.triangles.is_empty()).then(|| Aabb::of(m.positions.iter().copied())))
                .collect();
            for i in scene.instances {
                let (Some(l), Some(b)) = (comps.get(&i.id), own[i.mesh]) else { continue };
                let corners = (0..8).map(|k| {
                    let pick = |bit: usize, lo: f64, hi: f64| if k & bit == 0 { lo } else { hi };
                    let q = i.apply((pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z)));
                    v3(q.0, q.1, q.2)
                });
                let aabb = Aabb::of(corners);
                out.push((("comp".to_string(), i.id), Some(*l), aabb, Surface::Placed(scene.meshes[i.mesh].clone(), i)));
            }
            told(comps.len())?;
        }
        Ok(out)
    }

    /// World surface of an element that is checked by its mesh; `None` for the other kinds.
    pub fn clash_surface(&self, k: &ElKey) -> Result<Option<links::Body>, Error> {
        let side = ClashSide { only: Some(vec![k.clone()]), ..ClashSide::cats(&[clash_cat_of(&k.0)]) };
        Ok(self.mesh_elements(&[&side])?.first().map(|e| e.3.world().into_owned()))
    }

    /// Whether the element is in the model under the category of its key.
    pub fn clash_has(&self, k: &ElKey) -> Result<bool, Error> {
        if is_mep(&k.0) {
            let d: Option<String> =
                self.db.query_row("SELECT domain FROM mep_run WHERE id=?1", [k.1], |r| r.get(0)).optional()?;
            return Ok(d.and_then(|d| Domain::parse(&d)).is_some_and(|d| cat_of(d) == k.0));
        }
        let Some((table, _)) = HOSTS.iter().find(|(_, ks)| ks.split(',').any(|q| q.trim_matches('\'') == k.0)) else {
            return Ok(false);
        };
        if !crate::mesh_edit::has_table(&self.db, table)? {
            return Ok(false);
        }
        let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)");
        Ok(self.db.query_row(&sql, [k.1], |r| r.get(0))?)
    }

    /// Pairs (lower key first) that go into each other by design.
    fn by_design(&self, sides: &[&ClashSide]) -> Result<HashSet<(ElKey, ElKey)>, Error> {
        let asked = |cat: &str| sides.iter().any(|s| s.cats.iter().any(|c| c == cat));
        let mut out = HashSet::new();
        if asked("comp") {
            for (kind, col) in [("wall", "host_wall"), ("slab", "host_slab"), ("ceiling", "host_ceiling"), ("roof", "host_roof")] {
                let mut st = self.db.prepare(&format!("SELECT id, {col} FROM comp WHERE {col} IS NOT NULL"))?;
                for x in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
                    let (id, host) = x?;
                    out.insert(key_order(&("comp".to_string(), id), &(kind.to_string(), host)));
                }
            }
            if sides.iter().any(|s| s.cats.iter().any(|c| is_mep(c))) {
                let mut kind: HashMap<i64, &'static str> = HashMap::new();
                let mut st = self.db.prepare("SELECT id, domain FROM mep_run")?;
                for x in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
                    let (id, d) = x?;
                    if let Some(d) = Domain::parse(&d) {
                        kind.insert(id, cat_of(d));
                    }
                }
                for n in &self.network_now()?.nodes {
                    let Some((comp, _)) = &n.port else { continue };
                    for (run, _) in &n.arms {
                        if let Some(k) = kind.get(run) {
                            out.insert(key_order(&("comp".to_string(), *comp), &(k.to_string(), *run)));
                        }
                    }
                }
            }
        }
        if asked("railing") && asked("stair") {
            let mut st = self.db.prepare("SELECT id, stair FROM railing WHERE stair IS NOT NULL")?;
            for x in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
                let (id, stair) = x?;
                out.insert(key_order(&("railing".to_string(), id), &("stair".to_string(), stair)));
            }
        }
        Ok(out)
    }

    fn tied_walls(&self) -> Result<HashSet<i64>, Error> {
        let mut st = self.db.prepare(
            "SELECT w.id,w.level,w.ax,w.ay,w.bx,w.by,\
             (SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype) FROM wall w WHERE w.bulge=0",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                [r.get::<_, f64>(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
                r.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
            ))
        })?;
        Ok(tied_walls(&rows.collect::<Result<Vec<_>, _>>()?))
    }

    fn joined_walls(&self) -> Result<HashSet<(i64, i64)>, Error> {
        let mut st = self.db.prepare(
            "SELECT winner, loser FROM geom_join WHERE winner_kind='wall' AND loser_kind='wall'",
        )?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = HashSet::new();
        for x in rows {
            let (a, b) = x?;
            out.insert((a.min(b), a.max(b)));
        }
        Ok(out)
    }

    fn wall_axes(&self) -> Result<HashMap<i64, ([f64; 4], f64)>, Error> {
        let mut st = self.db.prepare(
            "SELECT w.id,w.ax,w.ay,w.bx,w.by,\
             (SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype) FROM wall w",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                [r.get::<_, f64>(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
                r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
            ))
        })?;
        let mut m = HashMap::new();
        for x in rows {
            let (id, ax, t) = x?;
            m.insert(id, (ax, t));
        }
        Ok(m)
    }

    /// Immediate computation (no thread): handy for tests and small models.
    pub fn clash_find(&self, p: &ClashParams) -> Result<Vec<ClashHit>, Error> {
        Ok(self.clash_input(p)?.run(&|_, _| true))
    }

    /// Where services lie in each other or in the structure: beams and columns, walls and slabs
    /// where no opening lets them through. Two runs of one network that
    /// meet at their common joint are no crossing: the fitting there belongs to both.
    pub fn mep_crossings(&self) -> Result<Vec<ClashHit>, Error> {
        const SERVICES: [&str; 4] = ["duct", "pipe", "conduit", "tray"];
        let hits = self.clash_find(&ClashParams {
            a: ClashSide::cats(&SERVICES),
            b: ClashSide::cats(&["duct", "pipe", "conduit", "tray", "column", "beam", "wall", "slab"]),
            tolerance: 0.01,
            clearance: false,
        })?;
        let mut joints: HashMap<i64, Vec<(usize, [f64; 3])>> = HashMap::new();
        for (i, n) in self.mep_network(None)?.nodes.iter().enumerate() {
            for (run, _) in &n.arms {
                joints.entry(*run).or_default().push((i, [n.at.0, n.at.1, n.at.2]));
            }
        }
        let mut size: HashMap<i64, f64> = HashMap::new();
        for id in self.mep_runs(None)? {
            let (w, h) = self.mep_run(id)?.section.envelope().wh();
            size.insert(id, w.max(h));
        }
        let service = |k: &ElKey| SERVICES.contains(&k.0.as_str());
        let of = |id: i64| joints.get(&id).map_or(&[][..], |v| &v[..]);
        Ok(hits
            .into_iter()
            .filter(|h| {
                if !service(&h.a) || !service(&h.b) {
                    return true;
                }
                let wide = |id: i64| size.get(&id).copied().unwrap_or(0.0);
                // a fitting reaches about one size from its joint
                let near = 0.15 + wide(h.a.1).max(wide(h.b.1));
                let at = h.at();
                let d = |q: &[f64; 3]| (0..3).map(|k| (q[k] - at[k]).powi(2)).sum::<f64>().sqrt();
                !of(h.a.1).iter().any(|(i, q)| d(q) < near && of(h.b.1).iter().any(|(j, _)| i == j))
            })
            .collect())
    }

    fn structure_levels(&self) -> Result<HashMap<ElKey, i64>, Error> {
        let mut m = HashMap::new();
        for (kind, table) in [
            ("wall", "wall"),
            ("slab", "slab"),
            ("column", "col"),
            ("beam", "beam"),
        ] {
            let mut st = self.db.prepare(&format!("SELECT id, level FROM {table}"))?;
            for x in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
                let (id, l) = x?;
                m.insert((kind.to_string(), id), l);
            }
        }
        Ok(m)
    }

    /// Body of each run (route pieces and fittings), section inflated by `grow`.
    fn run_bodies(&self, grow: f64, pick: impl Fn(i64) -> bool) -> Result<Vec<(i64, Body)>, Error> {
        Ok(net_bodies(&self.mep_network(None)?, grow, pick))
    }

    // ---- statuses ----

    fn clash_table(&self) -> Result<(), Error> {
        self.db
            .execute_batch(&format!("{DDL};{}{}", cascade_ddl(), gone_trigger()))?;
        Ok(())
    }

    /// Merges a run result with the statuses. A new pair is "New"; found again: "New" →
    /// "Active", "Resolved" → "Active" (it came back), "Reviewed"/"Accepted" are unchanged;
    /// vanished: "Accepted" stays, the rest become "Resolved".
    /// Pairs of other checks are untouched; pairs of deleted elements are forgotten.
    /// Sets the note of a found pair that has none yet.
    pub(crate) fn clash_note(&mut self, test: &str, a: &ElKey, b: &ElKey, note: &str) -> Result<(), Error> {
        let (a, b) = key_order(a, b);
        self.db.execute(
            "UPDATE clash_item SET comment=?5 WHERE test=?6 AND ka=?1 AND ia=?2 AND kb=?3 AND ib=?4 AND comment=''",
            params![a.0, a.1, b.0, b.1, note, test],
        )?;
        Ok(())
    }

    pub fn clash_merge(&mut self, test: &str, hits: &[ClashHit]) -> Result<ClashMerge, Error> {
        self.clash_merge_of(test, hits, &|_, _| true)
    }

    /// `clash_merge` for a partial run: a stored pair that was not found is resolved only if
    /// `ran` says the run looked at it.
    pub(crate) fn clash_merge_of(
        &mut self,
        test: &str,
        hits: &[ClashHit],
        ran: &dyn Fn(&ElKey, &ElKey) -> bool,
    ) -> Result<ClashMerge, Error> {
        self.clash_table()?;
        let run: i64 = self.db.query_row(
            "SELECT COALESCE(MAX(last_run),0)+1 FROM clash_item",
            [],
            |r| r.get(0),
        )?;
        let tx = self.db.unchecked_transaction()?;
        // rows left by deletions without the trigger (the file was edited before it existed)
        tx.execute(
            &format!(
                "DELETE FROM clash_item WHERE NOT {} OR NOT {}",
                exists_sql("clash_item.ka", "clash_item.ia"),
                exists_sql("clash_item.kb", "clash_item.ib")
            ),
            [],
        )?;
        let mut out = ClashMerge {
            run,
            ..Default::default()
        };
        let mut found: HashSet<(ElKey, ElKey)> = HashSet::new();
        for h in hits {
            let (a, b) = key_order(&h.a, &h.b);
            found.insert((a.clone(), b.clone()));
            let old: Option<String> = tx
                .query_row(
                    "SELECT status FROM clash_item \
                     WHERE test=?5 AND ka=?1 AND ia=?2 AND kb=?3 AND ib=?4",
                    params![a.0, a.1, b.0, b.1, test],
                    |r| r.get(0),
                )
                .optional()?;
            let status = match old.as_deref().and_then(ClashStatus::parse) {
                None => {
                    out.new += 1;
                    ClashStatus::New
                }
                Some(s) => {
                    out.still += 1;
                    match s {
                        ClashStatus::New | ClashStatus::Resolved => ClashStatus::Active,
                        s => s,
                    }
                }
            };
            tx.execute(
                "INSERT INTO clash_item(ka,ia,kb,ib,status,volume,lx,ly,lz,hx,hy,hz,level,present,\
                 first_run,last_run,test) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,1,?14,?14,?15) \
                 ON CONFLICT(test,ka,ia,kb,ib) DO UPDATE SET status=?5, volume=?6, lx=?7, ly=?8, \
                 lz=?9, hx=?10, hy=?11, hz=?12, level=?13, present=1, last_run=?14",
                params![
                    a.0,
                    a.1,
                    b.0,
                    b.1,
                    status.name(),
                    h.volume,
                    h.lo[0],
                    h.lo[1],
                    h.lo[2],
                    h.hi[0],
                    h.hi[1],
                    h.hi[2],
                    h.level,
                    run,
                    test
                ],
            )?;
        }
        let gone: Vec<(ElKey, ElKey, String)> = {
            let mut st = tx
                .prepare("SELECT ka,ia,kb,ib,status FROM clash_item WHERE present=1 AND test=?1")?;
            let rows = st.query_map([test], |r| {
                Ok((
                    (r.get::<_, String>(0)?, r.get::<_, i64>(1)?),
                    (r.get::<_, String>(2)?, r.get::<_, i64>(3)?),
                    r.get::<_, String>(4)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (a, b, st) in gone {
            if found.contains(&(a.clone(), b.clone())) || !ran(&a, &b) {
                continue;
            }
            let next = if st == ClashStatus::Approved.name() {
                st.as_str()
            } else {
                out.resolved += 1;
                ClashStatus::Resolved.name()
            };
            tx.execute(
                "UPDATE clash_item SET present=0, status=?5, last_run=?6 \
                 WHERE test=?7 AND ka=?1 AND ia=?2 AND kb=?3 AND ib=?4",
                params![a.0, a.1, b.0, b.1, next, run, test],
            )?;
        }
        tx.commit()?;
        Ok(out)
    }

    /// All stored pairs of all checks, ordered by check, category, id.
    pub fn clash_items(&self) -> Result<Vec<ClashItem>, Error> {
        self.clash_table()?;
        let mut st = self.db.prepare(
            "SELECT ka,ia,kb,ib,status,comment,volume,lx,ly,lz,hx,hy,hz,level,present,first_run,\
             last_run,test FROM clash_item ORDER BY test,ka,ia,kb,ib",
        )?;
        let rows = st.query_map([], |r| {
            Ok(ClashItem {
                test: r.get(17)?,
                a: (r.get(0)?, r.get(1)?),
                b: (r.get(2)?, r.get(3)?),
                status: ClashStatus::parse(&r.get::<_, String>(4)?).unwrap_or(ClashStatus::Active),
                comment: r.get(5)?,
                volume: r.get(6)?,
                lo: [r.get(7)?, r.get(8)?, r.get(9)?],
                hi: [r.get(10)?, r.get(11)?, r.get(12)?],
                level: r.get(13)?,
                present: r.get::<_, i64>(14)? != 0,
                first_run: r.get(15)?,
                last_run: r.get(16)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// One journal entry: undo gives the pair its status and comment back.
    pub fn clash_set_status(
        &mut self,
        test: &str,
        a: &ElKey,
        b: &ElKey,
        status: ClashStatus,
        comment: &str,
    ) -> Result<(), Error> {
        self.clash_table()?;
        let (a, b) = key_order(a, b);
        let was: Option<(String, String)> = self
            .db
            .query_row(
                "SELECT status, comment FROM clash_item \
                 WHERE test=?5 AND ka=?1 AND ia=?2 AND kb=?3 AND ib=?4",
                params![a.0, a.1, b.0, b.1, test],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some(was) = was else {
            return invalid("clash: no such pair");
        };
        if was.0 == status.name() && was.1 == comment {
            return Ok(());
        }
        const SET: &str = "UPDATE clash_item SET status=?5, comment=?6 \
             WHERE test=?7 AND ka=?1 AND ia=?2 AND kb=?3 AND ib=?4";
        self.op("clash_status", |db| {
            use rusqlite::types::Value as V;
            let text = |s: &str| V::Text(s.to_string());
            let old = vec![
                text(&a.0),
                V::Integer(a.1),
                text(&b.0),
                V::Integer(b.1),
                text(&was.0),
                text(&was.1),
                text(test),
            ];
            db.execute(SET, params![a.0, a.1, b.0, b.1, status.name(), comment, test])?;
            Ok(((), 0, crate::ops::Inv::default().sql(SET, old)))
        })
    }

    /// Forgets all stored pairs.
    pub fn clash_clear(&self) -> Result<(), Error> {
        self.clash_table()?;
        self.db.execute("DELETE FROM clash_item", [])?;
        Ok(())
    }

    // ---- extents and fixes ----

    /// Extents of an element: a run or a structure.
    pub fn clash_element_bounds(&self, keys: &[ElKey]) -> Result<Vec<Option<Aabb>>, Error> {
        let mep: HashSet<i64> = keys.iter().filter(|k| is_mep(&k.0)).map(|k| k.1).collect();
        let runs: HashMap<i64, Aabb> = if mep.is_empty() {
            HashMap::new()
        } else {
            self.run_bodies(0.0, |id| mep.contains(&id))?
                .into_iter()
                .map(|(i, b)| (i, b.aabb))
                .collect()
        };
        let st: HashMap<ElKey, Aabb> = if keys.iter().any(|k| !is_mep(&k.0) && !is_body(&k.0)) {
            let (ids, bodies) = self.structure_bodies()?;
            ids.into_iter()
                .zip(bodies)
                .map(|((k, i), b)| ((k.to_string(), i), b.aabb))
                .collect()
        } else {
            HashMap::new()
        };
        // one build for all of them: a lookup per element would walk every body each time
        let built: HashMap<(&str, i64), Aabb> = if keys.iter().any(|k| is_struct(&k.0)) {
            self.struct_meshes(None)?
                .into_iter()
                .filter(|m| is_struct(m.0) && !m.2.positions.is_empty())
                .map(|(k, i, m)| ((k, i), Aabb::of(m.positions.iter().copied())))
                .collect()
        } else {
            HashMap::new()
        };
        // one read for a large ask: a query per imported element is most of the time on a large model
        let meshes = if keys.iter().filter(|k| k.0 == "mesh").count() > 64 {
            self.stored_mesh_boxes()?
        } else {
            HashMap::new()
        };
        keys.iter()
            .map(|k| {
                if is_mep(&k.0) {
                    Ok(runs.get(&k.1).copied())
                } else if is_struct(&k.0) {
                    let kind = if k.0 == "iso_footing" { "footing" } else { k.0.as_str() };
                    Ok(built.get(&(kind, k.1)).copied())
                } else if is_body(&k.0) {
                    if let Some(b) = meshes.get(&k.1).filter(|_| k.0 == "mesh") {
                        return Ok(Some(*b));
                    }
                    self.body_box(&k.0, k.1)
                } else {
                    // the editor's table `col` is the structure's `column`
                    let kind = if k.0 == "col" { "column" } else { k.0.as_str() };
                    Ok(st.get(&(kind.to_string(), k.1)).copied())
                }
            })
            .collect()
    }

    fn stored_mesh_boxes(&self) -> Result<HashMap<i64, Aabb>, Error> {
        let mut st = self
            .db
            .prepare("SELECT mesh,minx,miny,minz,maxx,maxy,maxz FROM mesh_geo WHERE proto IS NOT NULL")?;
        let rows = st.query_map([], |r| {
            let lo = v3(r.get(1)?, r.get(2)?, r.get(3)?);
            let hi = v3(r.get(4)?, r.get(5)?, r.get(6)?);
            Ok((r.get::<_, i64>(0)?, Aabb::of([lo, hi])))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// World extents of an element that is not a structure body or a run; `None` when it has
    /// no geometry (a broken row is left out of a view, not an error).
    fn body_box(&self, kind: &str, id: i64) -> Result<Option<Aabb>, Error> {
        let of_meshes = |ms: Vec<ddc_geom::mesh::Mesh>| {
            let pts: Vec<_> = ms.iter().flat_map(|m| m.positions.iter().copied()).collect();
            (!pts.is_empty()).then(|| Aabb::of(pts))
        };
        Ok(match kind {
            "opening" => self.opening_box(id)?,
            "curtain_wall" => self.curtain_box(id)?,
            "comp" => self.stored_box("SELECT x0,y0,z0,x1,y1,z1 FROM comp_qty WHERE comp=?1", id)?,
            "roof" => of_meshes(self.roof_mesh(id).into_iter().collect()),
            "ceiling" => of_meshes(self.ceiling_mesh(id).into_iter().collect()),
            "stair" => of_meshes(self.stair_meshes(id).unwrap_or_default()),
            "railing" => of_meshes(self.railing_meshes(id).unwrap_or_default()),
            "mass" => of_meshes(self.mass_body(id).map(|b| b.to_mesh()).into_iter().collect()),
            "solid" => self.stored_box("SELECT x0,y0,z0,x1,y1,z1 FROM solid_qty WHERE solid=?1 AND error IS NULL", id)?,
            // the derived cache holds the world box; a row not built yet is read from the mesh
            "mesh" => match self.stored_box(
                "SELECT minx,miny,minz,maxx,maxy,maxz FROM mesh_geo WHERE mesh=?1 AND proto IS NOT NULL",
                id,
            )? {
                Some(b) => Some(b),
                None => of_meshes(self.imported_mesh(id).map(|m| m.mesh).into_iter().collect()),
            },
            _ => None,
        })
    }

    fn stored_box(&self, sql: &str, id: i64) -> Result<Option<Aabb>, Error> {
        let b = self
            .db
            .query_row(sql, [id], |r| {
                Ok([r.get::<_, f64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?])
            })
            .optional()?;
        Ok(b.map(|b| Aabb::of([v3(b[0], b[1], b[2]), v3(b[3], b[4], b[5])])))
    }

    /// A door, window or void: its part of the host wall's body, sill to head.
    fn opening_box(&self, id: i64) -> Result<Option<Aabb>, Error> {
        let row = self
            .db
            .query_row(
                "SELECT w.ax,w.ay,w.bx,w.by,w.bulge,w.base_offset+l.elevation,w.offset0,                 (SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype),                 o.along,o.width,o.sill,o.height                  FROM opening o JOIN wall w ON w.id=o.wall JOIN level l ON l.id=w.level WHERE o.id=?1",
                [id],
                |r| {
                    Ok((
                        [r.get::<_, f64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
                        r.get::<_, Option<f64>>(6)?,
                        r.get::<_, Option<f64>>(7)?.unwrap_or(0.0),
                        [r.get::<_, f64>(8)?, r.get(9)?, r.get(10)?, r.get(11)?],
                    ))
                },
            )
            .optional()?;
        let Some(([ax, ay, bx, by, bulge, z0], off0, t, [along, width, sill, h])) = row else {
            return Ok(None);
        };
        let pts = super::arc_points(v2(ax, ay), v2(bx, by), bulge);
        let seg = super::arc_len(v2(ax, ay), v2(bx, by), bulge) / (pts.len() - 1) as f64;
        if seg.is_nan() || seg <= 1e-9 {
            return Ok(None);
        }
        let off = off0.map(|o| o - t / 2.0).unwrap_or(0.0);
        let (zl, zh) = (z0 + sill, z0 + sill + h);
        let mut corners = vec![];
        for (k, w) in pts.windows(2).enumerate() {
            let s0 = seg * k as f64;
            let (u0, u1) = (along.max(s0), (along + width).min(s0 + seg));
            if u1 - u0 <= 1e-9 {
                continue;
            }
            let at = |u: f64| w[0] + (w[1] - w[0]) * ((u - s0) / seg);
            for p in ddc_geom::mep::clash::wall_footprint(at(u0), at(u1), t, off) {
                corners.extend([v3(p.x, p.y, zl), v3(p.x, p.y, zh)]);
            }
        }
        Ok((!corners.is_empty()).then(|| Aabb::of(corners)))
    }

    /// A curtain wall's plane: its axis from base to top.
    fn curtain_box(&self, id: i64) -> Result<Option<Aabb>, Error> {
        let row = self
            .db
            .query_row(
                "SELECT c.ax,c.ay,c.bx,c.by,c.bulge,c.base_offset+l.elevation,c.height                  FROM curtain_wall c JOIN level l ON l.id=c.level WHERE c.id=?1",
                [id],
                |r| Ok([r.get::<_, f64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?]),
            )
            .optional()?;
        let Some([ax, ay, bx, by, bulge, z0, h]) = row else {
            return Ok(None);
        };
        let pts = super::arc_points(v2(ax, ay), v2(bx, by), bulge);
        let corners = pts.iter().flat_map(|p| [v3(p.x, p.y, z0), v3(p.x, p.y, z0 + h)]);
        Ok(Some(Aabb::of(corners)))
    }

    /// Obstacle bypass: the run rises (`up`) over it or drops under it at 45° with clearance
    /// `gap`; affected segments get a "hump". Only for horizontal segments and routes
    /// without slope.
    pub fn clash_fix_reroute(
        &self,
        item: &ClashItem,
        up: bool,
        gap: f64,
    ) -> Result<ClashFix, Error> {
        if is_mep(&item.a.0) && is_mep(&item.b.0) {
            return self.clash_fix_jog(item, up, gap);
        }
        let (run, other) = if is_mep(&item.a.0) {
            (&item.a, &item.b)
        } else if is_mep(&item.b.0) {
            (&item.b, &item.a)
        } else {
            return invalid("reroute: no network run in the pair");
        };
        let ob = self
            .clash_element_bounds(std::slice::from_ref(other))?
            .remove(0)
            .ok_or_else(|| Error::Invalid("reroute: obstacle not found".into()))?;
        self.reroute_around(run.1, &ob, up, gap)
    }

    /// Hump of run `run` over (`up`) or under the box `ob`, with clearance `gap`.
    pub(crate) fn reroute_around(
        &self,
        run: i64,
        ob: &Aabb,
        up: bool,
        gap: f64,
    ) -> Result<ClashFix, Error> {
        let spec = self.mep_run(run)?;
        if spec.slope != 0.0 {
            return invalid("reroute: run with slope");
        }
        let (w, h) = spec.section.envelope().wh();
        let (hh, margin) = (h / 2.0, gap + w / 2.0);
        let (z_new, pts) = (
            if up {
                ob.max.z + gap + hh
            } else {
                ob.min.z - gap - hh
            },
            &spec.points,
        );
        let mut out = vec![pts[0]];
        let mut changed = false;
        for k in 0..pts.len() - 1 {
            let (p, q) = (pts[k], pts[k + 1]);
            let (dx, dy, dz) = (q.0 - p.0, q.1 - p.1, q.2 - p.2);
            let len = (dx * dx + dy * dy).sqrt();
            let flat = dz.abs() < 1e-6 && len > 1e-6;
            let vertical_overlap = p.2 + hh + gap >= ob.min.z && p.2 - hh - gap <= ob.max.z;
            let span = if flat && vertical_overlap {
                clip_rect(
                    (p.0, p.1),
                    (dx, dy),
                    (ob.min.x - margin, ob.min.y - margin),
                    (ob.max.x + margin, ob.max.y + margin),
                )
            } else {
                None
            };
            if let Some((t0, t1)) = span {
                let ramp = (z_new - p.2).abs();
                let at = |s: f64, z: f64| (p.0 + dx * s / len, p.1 + dy * s / len, z);
                let (s0, s1) = (t0 * len, t1 * len);
                let (r0, r1) = ((s0 - ramp).max(0.0), (s1 + ramp).min(len));
                for (s, z) in [(r0, p.2), (s0, z_new), (s1, z_new), (r1, q.2)] {
                    out.push(at(s, z));
                }
                changed = true;
            }
            out.push(q);
        }
        if !changed {
            return invalid("reroute: segment does not cross the obstacle");
        }
        let mut dedup: Vec<(f64, f64, f64)> = vec![];
        for p in out {
            if dedup
                .last()
                .is_none_or(|l| (l.0 - p.0).abs() + (l.1 - p.1).abs() + (l.2 - p.2).abs() > 1e-6)
            {
                dedup.push(p);
            }
        }
        let mut spec = spec;
        spec.points = dedup;
        Ok(ClashFix::Reroute { run, spec })
    }

    /// Sleeve: a "void" opening in a wall or a hole in a slab around the intersection, with clearance.
    pub fn clash_fix_sleeve(&self, item: &ClashItem, gap: f64) -> Result<ClashFix, Error> {
        self.sleeve_fix(item, gap, 0.0)
    }

    /// Sleeve with clearance `gap`, its sizes rounded up to whole `step`s (0: not rounded).
    pub(crate) fn sleeve_fix(&self, item: &ClashItem, gap: f64, step: f64) -> Result<ClashFix, Error> {
        let host = [&item.a, &item.b]
            .into_iter()
            .find(|k| k.0 == "wall" || k.0 == "slab")
            .ok_or_else(|| Error::Invalid("sleeve: only for walls and slabs".into()))?;
        if !(is_mep(&item.a.0) || is_mep(&item.b.0)) {
            return invalid("sleeve: no network run in the pair");
        }
        let (lo, hi) = (item.lo, item.hi);
        if host.0 == "wall" {
            let (ax, ay, bx, by, bulge, z0, wh): (f64, f64, f64, f64, f64, f64, f64) =
                self.db.query_row(
                    "SELECT w.ax,w.ay,w.bx,w.by,w.bulge,w.base_offset+l.elevation,w.height \
                     FROM wall w JOIN level l ON l.id=w.level WHERE w.id=?1",
                    [host.1],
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
                )?;
            let (wa, wb) = (v2(ax, ay), v2(bx, by));
            let pts = super::arc_points(wa, wb, bulge);
            let l = super::arc_len(wa, wb, bulge);
            if l < 1e-6 {
                return invalid("sleeve: wall has zero length");
            }
            // `along` is the arc length; arc_points chords are equal, the parameter is by the nearest axis point
            let seg = l / (pts.len() - 1) as f64;
            let u = |x: f64, y: f64| -> f64 {
                let q = v2(x, y);
                let mut best = (f64::INFINITY, 0.0);
                for (k, w) in pts.windows(2).enumerate() {
                    let d = w[1] - w[0];
                    let dd = d.x * d.x + d.y * d.y;
                    let r = q - w[0];
                    let t = if dd > 1e-18 {
                        ((r.x * d.x + r.y * d.y) / dd).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let dist = (w[0] + d * t - q).len();
                    if dist < best.0 {
                        best = (dist, seg * (k as f64 + t));
                    }
                }
                best.1
            };
            let us = [
                u(lo[0], lo[1]),
                u(lo[0], hi[1]),
                u(hi[0], lo[1]),
                u(hi[0], hi[1]),
            ];
            let (u0, u1) = round_span(
                us.iter().cloned().fold(f64::INFINITY, f64::min) - gap,
                us.iter().cloned().fold(f64::NEG_INFINITY, f64::max) + gap,
                step,
            );
            let (u0, u1) = (u0.max(0.0), u1.min(l));
            if u1 - u0 < 1e-3 {
                return invalid("sleeve: outside the wall");
            }
            let (sill, top) = round_span(lo[2] - gap - z0, hi[2] + gap - z0, step);
            let (sill, top) = (sill.max(0.0), top.min(wh));
            if top - sill < 1e-3 {
                return invalid("sleeve: outside the wall height");
            }
            // overlapping an opening would subtract it from the wall body twice
            let overlap: i64 = self.db.query_row(
                "SELECT count(*) FROM opening WHERE wall=?1 AND along<?3 AND along+width>?2 \
                 AND sill<?5 AND sill+height>?4",
                params![host.1, u0, u1, sill, top],
                |r| r.get(0),
            )?;
            if overlap > 0 {
                return invalid("sleeve: overlaps an existing opening");
            }
            Ok(ClashFix::Opening {
                wall: host.1,
                spec: OpeningSpec {
                    along: u0,
                    width: u1 - u0,
                    sill,
                    height: top - sill,
                    kind: "void".into(),
                },
            })
        } else {
            let rings = self.slab_rings(host.1)?;
            let Some((outer, holes)) = rings.split_first() else {
                return invalid("sleeve: slab has no outline");
            };
            let (x0, x1) = round_span(lo[0] - gap, hi[0] + gap, step);
            let (y0, y1) = round_span(lo[1] - gap, hi[1] + gap, step);
            let mut holes = holes.to_vec();
            holes.push(vec![(x0, y0), (x0, y1), (x1, y1), (x1, y0)]);
            Ok(ClashFix::SlabHole {
                slab: host.1,
                outer: outer.clone(),
                holes,
            })
        }
    }

    /// Applies a fix: one journal operation, reverted by `undo`.
    pub fn apply_clash_fix(&mut self, fix: &ClashFix) -> Result<(), Error> {
        match fix {
            ClashFix::Reroute { run, spec } => {
                self.jog_buildable(fix, &Default::default())?;
                self.update_mep_run(*run, spec)
            }
            ClashFix::Opening { wall, spec } => self.add_opening(*wall, spec).map(|_| ()),
            ClashFix::SlabHole { slab, outer, holes } => {
                self.set_slab_boundary(*slab, outer, holes)
            }
            // one undo step comes from the caller's operation (`apply_check_fix`, a plan step)
            ClashFix::Bulk { key, mode, gap } => self.clash_bulk_run(key, *mode, *gap).map(|_| ()),
        }
    }
}

/// `a`..`b` grown evenly on both sides to a whole number of `step`s; `step` 0 keeps it.
fn round_span(a: f64, b: f64, step: f64) -> (f64, f64) {
    if step <= 0.0 {
        return (a, b);
    }
    let w = b - a;
    let d = ((w / step - 1e-9).ceil().max(1.0) * step - w) / 2.0;
    (a - d, b + d)
}

/// Segment p + t·d, t ∈ [0,1], inside a rectangle: the interval (t0, t1) or None.
fn clip_rect(p: (f64, f64), d: (f64, f64), lo: (f64, f64), hi: (f64, f64)) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, d, lo, hi) in [(p.0, d.0, lo.0, hi.0), (p.1, d.1, lo.1, hi.1)] {
        if d.abs() < 1e-12 {
            if p < lo || p > hi {
                return None;
            }
        } else {
            let (a, b) = ((lo - p) / d, (hi - p) / d);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
    }
    (t1 - t0 > 1e-9).then_some((t0, t1))
}
