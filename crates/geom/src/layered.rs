// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Layered strips (walls) and their 2D joins (KERNEL.md §5).
//!
//! Joins are solved in plan: at each node the wall ends are trimmed along the line between
//! the intersection points of adjacent faces. Layers of any thickness meet without gaps or
//! overlaps, then each layer is extruded.
//!
//! Layer priority (lower is more important): at a T node the layer of the abutting wall runs
//! through less important host layers (which receive a cut) up to the first equal or more
//! important one; at a corner node the join path follows the face lattice: equal layers
//! meet in a miter, the less important one butts against the other.

use std::cmp::Ordering;

use crate::brep::Solid;
use crate::grid::{bbox_of, Bbox, BoxGrid};
use crate::math::{Tol, V2};
use crate::profile::{Profile, ProfileError};
use crate::wall_edit::{EndPrefs, JoinKind};

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub thickness: f64,
    /// Lower is more important (1 = structural, 5 = finish).
    pub priority: u8,
}

impl Layer {
    pub const DEFAULT_PRIORITY: u8 = 1;
    pub fn new(thickness: f64) -> Self {
        Self::with_priority(thickness, Self::DEFAULT_PRIORITY)
    }
    pub fn with_priority(thickness: f64, priority: u8) -> Self {
        Layer {
            thickness,
            priority,
        }
    }
}

/// Wall in plan: axis a→b, layers are stacked toward the left normal starting at offset `offset0`.
#[derive(Clone, Debug)]
pub struct Strip {
    pub a: V2,
    pub b: V2,
    pub layers: Vec<Layer>,
    pub offset0: f64,
    pub base: f64,
    pub height: f64,
}

/// Rectangular opening in wall coordinates: measured from point `a` along the axis.
#[derive(Clone, Copy, Debug)]
pub struct Opening {
    pub along: f64,
    pub width: f64,
    pub sill: f64,
    pub height: f64,
}

/// An opening lies on an axis of length `len` under height `height`, up to the length tolerance
/// (an edge flush with the wall end must not fail on float rounding); sizes must be positive.
pub fn opening_within(o: &Opening, len: f64, height: f64) -> bool {
    let eps = Tol::default().length;
    o.width > 0.0
        && o.height > 0.0
        && o.along >= -eps
        && o.along + o.width <= len + eps
        && o.sill >= -eps
        && o.sill + o.height <= height + eps
}

#[derive(Debug, PartialEq)]
pub enum JoinError {
    /// A coordinate, offset, base or height is not a finite number.
    NonFinite {
        strip: usize,
    },
    ZeroLength {
        strip: usize,
    },
    NoLayers {
        strip: usize,
    },
    Overlapping {
        a: usize,
        b: usize,
    },
    Degenerate {
        strip: usize,
        layer: usize,
        cause: ProfileError,
    },
    OpeningOutside {
        strip: usize,
        opening: usize,
    },
    /// Walls `a` and `b` are nearly parallel: no join is built at the node.
    NearlyParallel {
        a: usize,
        b: usize,
    },
    /// The split point is not strictly inside the axis.
    SplitOutside,
    /// Opening `opening` straddles the split point.
    OpeningStraddlesSplit {
        opening: usize,
    },
    /// Two cuts in layer `layer` of wall `strip` (from walls `a` and `b`) overlap.
    CutOverlap {
        strip: usize,
        layer: usize,
        a: usize,
        b: usize,
    },
    /// The arc axis of wall `strip` is degenerate (crate::arc).
    Arc {
        strip: usize,
        cause: crate::arc::ArcError,
    },
}

impl std::fmt::Display for JoinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use JoinError as E;
        match self {
            E::NonFinite { strip } => write!(f, "wall {strip}: a coordinate or size is not a finite number"),
            E::ZeroLength { strip } => write!(f, "wall {strip} has zero length"),
            E::NoLayers { strip } => write!(f, "wall {strip} has no layers"),
            E::Overlapping { a, b } => write!(f, "walls {a} and {b} overlap"),
            E::Degenerate { strip, layer, .. } => write!(f, "layer {layer} of wall {strip} has no valid outline"),
            E::OpeningOutside { strip, opening } => write!(f, "opening {opening} lies outside wall {strip}"),
            E::NearlyParallel { a, b } => write!(f, "walls {a} and {b} are nearly parallel, no join is built"),
            E::SplitOutside => f.write_str("the split point is not inside the wall axis"),
            E::OpeningStraddlesSplit { opening } => write!(f, "opening {opening} straddles the split point"),
            E::CutOverlap { strip, layer, a, b } => write!(f, "cuts of walls {a} and {b} overlap in layer {layer} of wall {strip}"),
            E::Arc { strip, cause } => write!(f, "arc wall {strip}: {cause}"),
        }
    }
}

/// End of a layer piece: the trim line. `None` is a square end along the normal at the wall end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cap {
    pub p: V2,
    pub d: V2,
}

/// Pieces of one layer along the axis: ends [start, end]. Through cuts split a layer into pieces.
pub type LayerPieces = Vec<[Option<Cap>; 2]>;

/// Layer without joins or cuts: a single piece with square ends.
pub fn plain_pieces(s: &Strip) -> Vec<LayerPieces> {
    vec![vec![[None, None]]; s.layers.len()]
}

#[derive(Debug)]
pub struct Joined {
    /// For each wall, for each layer: pieces with their ends.
    pub pieces: Vec<Vec<LayerPieces>>,
    /// Filler polygons at nodes of 3+ walls.
    pub fillers: Vec<Vec<V2>>,
    /// Owner of each filler (wall, layer): the highest-priority layer at the node,
    /// ties broken by the higher wall, then the lower wall index. Its area counts toward the owner's quantities.
    pub filler_owners: Vec<(usize, usize)>,
}

#[derive(Debug, PartialEq)]
pub struct LayerQty {
    pub plan_area: f64,
    pub volume: f64,
}

impl Strip {
    pub fn dir(&self) -> V2 {
        let d = self.b - self.a;
        d * (1.0 / d.len())
    }
    pub fn normal(&self) -> V2 {
        let d = self.dir();
        V2 { x: -d.y, y: d.x }
    }
    pub fn length(&self) -> f64 {
        (self.b - self.a).len()
    }
    /// Layer face offsets: len = layers + 1, ascending.
    pub fn bounds(&self) -> Vec<f64> {
        let mut out = vec![self.offset0];
        for l in &self.layers {
            out.push(out.last().unwrap() + l.thickness);
        }
        out
    }
}

/// Lower bound on the sine of the angle for line intersection: below it the point falls
/// outside meaningful coordinates even with `tol.angle = 0`.
const MIN_SIN: f64 = 1e-12;

/// Intersection of lines p1+d1·s and p2+d2·u. `None` if the sine of the angle between them
/// (over normalized directions) is at most `max(angle, MIN_SIN)`.
fn intersect(p1: V2, d1: V2, p2: V2, d2: V2, angle: f64) -> Option<V2> {
    let (l1, l2) = (d1.len(), d2.len());
    if !(l1 > 0.0 && l2 > 0.0) {
        return None;
    }
    let sin = d1.cross(d2) / (l1 * l2);
    if !(sin.abs() > angle.max(MIN_SIN)) {
        return None;
    }
    let p = p1 + d1 * ((p2 - p1).cross(d2) / d1.cross(d2));
    (p.x.is_finite() && p.y.is_finite()).then_some(p)
}

/// Wall end at a node, in node coordinates: t runs from the node along the wall, n is the left normal of t.
#[derive(Clone, Copy)]
struct End {
    strip: usize,
    at_b: bool,
    t: V2,
    n: V2,
    smin: f64,
    smax: f64,
}

fn end_frame(strips: &[Strip], strip: usize, at_b: bool) -> End {
    let s = &strips[strip];
    let bounds = s.bounds();
    let (lo, hi) = (bounds[0], *bounds.last().unwrap());
    let (t, n, smin, smax) = if at_b {
        (-s.dir(), -s.normal(), -hi, -lo)
    } else {
        (s.dir(), s.normal(), lo, hi)
    };
    End {
        strip,
        at_b,
        t,
        n,
        smin,
        smax,
    }
}

/// Splits a wall in two at the axis point at distance `t` from `a`; layers and height are preserved.
pub fn split_at(s: &Strip, t: f64, tol: Tol) -> Result<(Strip, Strip), JoinError> {
    let len = s.length();
    if len <= tol.length || t <= tol.length || t >= len - tol.length {
        return Err(JoinError::SplitOutside);
    }
    let m = s.a + s.dir() * t;
    Ok((Strip { b: m, ..s.clone() }, Strip { a: m, ..s.clone() }))
}

/// Distributes openings between the two halves of a split at `t`: right-hand ones get `along` measured from the new point.
/// An opening straddling `t` is an error carrying its index.
pub fn split_openings(
    openings: &[Opening],
    t: f64,
) -> Result<(Vec<Opening>, Vec<Opening>), JoinError> {
    let eps = Tol::default().length;
    let (mut left, mut right) = (vec![], vec![]);
    for (k, o) in openings.iter().enumerate() {
        if o.along + o.width <= t + eps {
            left.push(*o);
        } else if o.along >= t - eps {
            right.push(Opening {
                along: o.along - t,
                ..*o
            });
        } else {
            return Err(JoinError::OpeningStraddlesSplit { opening: k });
        }
    }
    Ok((left, right))
}

/// Splits walls whose axes cross at interior points: the wall with the higher index
/// is split at the crossing, so `join` sees two T joins on the through wall.
pub fn resolve_crossings(strips: &[Strip], tol: Tol) -> Vec<Strip> {
    // A wall is split by crossings with the finished pieces of lower-index walls; neighbors come from the grid.
    let boxes: Vec<Bbox> = strips
        .iter()
        .map(|s| bbox_of(&[s.a, s.b], tol.length))
        .collect();
    let grid = BoxGrid::new(&boxes);
    let mut done: Vec<Vec<Strip>> = Vec::with_capacity(strips.len());
    let mut cand = vec![];
    for (j, s) in strips.iter().enumerate() {
        let mut mine = vec![s.clone()];
        grid.query(&boxes[j], &mut cand);
        for &i in cand.iter().take_while(|&&i| i < j) {
            for si in &done[i] {
                // Line si crosses axis s at a single point: only the piece `mine` containing it
                // (ordered along s) and its neighbors at the tolerance boundary are checked.
                let (d1, ds) = (si.b - si.a, s.dir());
                let den = d1.cross(ds);
                if den.abs() < 1e-12 * d1.len() {
                    continue;
                }
                let tau = (si.a - s.a).cross(d1) / -den;
                let at = mine.partition_point(|m| (m.b - s.a).dot(ds) < tau);
                for q in at.saturating_sub(1)..(at + 2).min(mine.len()) {
                    if let Some((p, r)) = crossing_split(si, &mine[q], tol) {
                        mine[q] = p;
                        mine.insert(q + 1, r);
                        break;
                    }
                }
            }
        }
        done.push(mine);
    }
    done.into_iter().flatten().collect()
}

/// Splits `sj` at the axis crossing with `si` if it lies inside both walls.
fn crossing_split(si: &Strip, sj: &Strip, tol: Tol) -> Option<(Strip, Strip)> {
    if si.length() <= tol.length || sj.length() <= tol.length {
        return None;
    }
    let (d1, d2) = (si.b - si.a, sj.b - sj.a);
    let den = d1.cross(d2);
    if den.abs() < 1e-12 * d1.len() * d2.len() {
        return None;
    }
    let u = (sj.a - si.a).cross(d2) / den;
    let v = (sj.a - si.a).cross(d1) / den;
    let (ti, tj) = (u * d1.len(), v * d2.len());
    let inside = |t: f64, l: f64| t > tol.length && t < l - tol.length;
    if inside(ti, d1.len()) && inside(tj, d2.len()) {
        split_at(sj, tj, tol).ok()
    } else {
        None
    }
}

/// Solves all joins of a wall network. Deterministic: the traversal order is fixed.
pub fn join(strips: &[Strip], tol: Tol) -> Result<Joined, JoinError> {
    join_with(strips, &[], tol)
}

/// Join preferences per wall end [a, b]; `None` is the default join.
pub type JoinPrefs = [Option<EndPrefs>; 2];

/// Preferences of a wall given without any: its caller does not read the cuts of
/// [`crate::crossing::corner_cuts`], so a higher layered wall is not run over a lower one.
pub(crate) const TURN: JoinPrefs = [Some(EndPrefs { kind: JoinKind::Turn, allowed: true }); 2];

/// An end overshoot beyond `REACH_K` thicknesses means an acute angle: the join is replaced by square ends.
pub const REACH_K: f64 = 4.0;

/// `join` with join overrides: disallow (the end joins neither at a corner, nor at a T, nor at a 3+ node),
/// corner type for two walls (butt / miter / square), overshoot limit at an acute angle.
pub fn join_with(strips: &[Strip], prefs: &[JoinPrefs], tol: Tol) -> Result<Joined, JoinError> {
    join_all(strips, prefs, tol).map_err(Faults::first)
}

/// A joint that cannot be built, with the wall ends of its node (none when the fault is of one wall).
#[derive(Debug)]
pub(crate) struct Fault {
    pub err: JoinError,
    pub ends: Vec<(usize, bool)>,
}

/// All faults of a join in a fixed order; never empty.
#[derive(Debug)]
pub(crate) struct Faults(pub Vec<Fault>);

impl From<JoinError> for Faults {
    fn from(err: JoinError) -> Self {
        Faults(vec![Fault { err, ends: vec![] }])
    }
}

impl Faults {
    pub fn first(mut self) -> JoinError {
        self.0.swap_remove(0).err
    }
}

/// Walls one above the other share no height: they neither meet at a node nor carry each other's ends.
fn stacked(x: &Strip, y: &Strip, tol: Tol) -> bool {
    let under = |lo: &Strip, hi: &Strip| lo.base + lo.height <= hi.base + tol.length;
    x.height > tol.length && y.height > tol.length && (under(x, y) || under(y, x))
}

/// `join_with` that reports every node it cannot solve, not only the first.
pub(crate) fn join_all(strips: &[Strip], prefs: &[JoinPrefs], tol: Tol) -> Result<Joined, Faults> {
    for (i, s) in strips.iter().enumerate() {
        let finite = [s.a.x, s.a.y, s.b.x, s.b.y, s.offset0, s.base, s.height]
            .iter()
            .all(|v| v.is_finite())
            && s.layers.iter().all(|l| l.thickness.is_finite());
        if !finite {
            return Err(JoinError::NonFinite { strip: i }.into());
        }
        if s.length() <= tol.length {
            return Err(JoinError::ZeroLength { strip: i }.into());
        }
        if s.layers.is_empty() {
            return Err(JoinError::NoLayers { strip: i }.into());
        }
    }
    let point = |i: usize, at_b: bool| if at_b { strips[i].b } else { strips[i].a };
    let boxes: Vec<Bbox> = strips.iter().map(|s| strip_box(s, tol)).collect();
    let hosts = BoxGrid::new(&boxes);

    // Nodes: groups of ends coinciding within tolerance; neighbors come from the grid, candidates
    // in ascending index order, as in an exhaustive scan.
    let ends: Vec<(usize, bool)> = (0..strips.len())
        .flat_map(|i| [(i, false), (i, true)])
        .collect();
    let end_boxes: Vec<Bbox> = ends
        .iter()
        .map(|&(i, b)| bbox_of(&[point(i, b)], tol.length))
        .collect();
    let end_grid = BoxGrid::new(&end_boxes);
    let pref = |(i, at_b): (usize, bool)| prefs.get(i).unwrap_or(&TURN)[at_b as usize];
    let free = |k: usize| pref(ends[k]).is_some_and(|p| !p.allowed);
    let mut used = vec![false; ends.len()];
    let mut groups: Vec<Vec<usize>> = vec![];
    let mut cand = vec![];
    for k in 0..ends.len() {
        if used[k] {
            continue;
        }
        if free(k) {
            used[k] = true;
            groups.push(vec![k]);
            continue;
        }
        let node = point(ends[k].0, ends[k].1);
        end_grid.query(&end_boxes[k], &mut cand);
        let mut group: Vec<usize> = vec![];
        for &m in &cand {
            if m >= k
                && !used[m]
                && !free(m)
                && (point(ends[m].0, ends[m].1) - node).len() <= tol.length
                && !group.iter().any(|&g| stacked(&strips[ends[g].0], &strips[ends[m].0], tol))
            {
                group.push(m);
            }
        }
        group.iter().for_each(|&m| used[m] = true);
        groups.push(group);
    }

    // An end alone at its node may be half of a corner that both walls run past; its other half is
    // among the walls it lies in (end `m` of wall `j` is `2j` or `2j + 1`).
    let mut single = vec![false; ends.len()];
    for g in groups.iter().filter(|g| g.len() == 1 && !free(g[0])) {
        single[g[0]] = true;
    }
    let mut nodes: Vec<(Vec<usize>, Option<V2>)> = Vec::with_capacity(groups.len());
    let mut taken = vec![false; ends.len()];
    for g in groups {
        let k = g[0];
        if taken[k] {
            continue;
        }
        let mut other = None;
        if single[k] {
            hosts.query(&end_boxes[k], &mut cand);
            other = cand
                .iter()
                .filter(|&&j| j != ends[k].0)
                .flat_map(|&j| [2 * j, 2 * j + 1])
                .filter(|&m| m > k && single[m] && !taken[m])
                .find_map(|m| Some((m, passed_corner(strips, ends[k], ends[m], tol)?)));
        }
        match other {
            Some((m, x)) => {
                taken[m] = true;
                nodes.push((vec![k, m], Some(x)));
            }
            None => nodes.push((g, None)),
        }
    }

    let solve = |(group, corner): &(Vec<usize>, Option<V2>)| -> Result<NodeOut, JoinError> {
        let mut cand = vec![];
        let ends_of: Vec<(usize, bool)> = group.iter().map(|&m| ends[m]).collect();
        if let (Some(x), [e, f]) = (*corner, &ends_of[..]) {
            // the two run on past `x` and must not host each other; a wall running through it still does
            hosts.query(&bbox_of(&[x], tol.length), &mut cand);
            cand.retain(|&j| j != e.0 && j != f.0);
            let out = solve_node(strips, &cand, &ends_of, x, tol)?;
            let chosen = [pref(*e), pref(*f)];
            let ([pe, pf], met) = corner_prefs(strips, [*e, *f], chosen, &out, x, tol);
            let out = if met { out } else { one_line(strips, [*e, *f], chosen, x, tol, out) };
            return Ok(corner_override(strips, *e, *f, pe, pf, met, x, tol, out));
        }
        let node = point(ends[group[0]].0, ends[group[0]].1);
        hosts.query(&end_boxes[group[0]], &mut cand);
        if group.len() == 1 && free(group[0]) {
            return Ok(NodeOut {
                caps: vec![],
                cuts: vec![],
                filler: None,
                corner: false,
            });
        }
        let out = solve_node(strips, &cand, &ends_of, node, tol)?;
        Ok(match ends_of[..] {
            [e, f] => {
                let chosen = [pref(e), pref(f)];
                let ([pe, pf], met) = corner_prefs(strips, [e, f], chosen, &out, node, tol);
                let out = if met { out } else { one_line(strips, [e, f], chosen, node, tol, out) };
                step(strips, [e, f], chosen, node, tol, corner_override(strips, e, f, pe, pf, met, node, tol, out))
            }
            _ => out,
        })
    };
    let outs: Vec<Result<NodeOut, JoinError>> = par_map(&nodes, solve);

    let mut caps: Vec<[Vec<Option<Cap>>; 2]> = strips
        .iter()
        .map(|s| [vec![None; s.layers.len()], vec![None; s.layers.len()]])
        .collect();
    let mut cuts: Vec<Cut> = vec![];
    let mut fillers = vec![];
    let mut filler_owners = vec![];
    let mut faults = vec![];
    for ((group, _), o) in nodes.iter().zip(outs) {
        let o = match o {
            Ok(o) => o,
            Err(err) => {
                faults.push(Fault { err, ends: group.iter().map(|&m| ends[m]).collect() });
                continue;
            }
        };
        for (i, at_b, c) in o.caps {
            caps[i][at_b as usize] = c;
        }
        cuts.extend(o.cuts);
        if let Some((f, owner)) = o.filler {
            fillers.push(f);
            filler_owners.push(owner);
        }
    }
    if !faults.is_empty() {
        return Err(Faults(faults));
    }
    let pieces = build_pieces(strips, &caps, &cuts, tol)?;
    Ok(Joined {
        pieces,
        fillers,
        filler_owners,
    })
}

/// Solution for one node: end trims, host cuts, filler.
struct NodeOut {
    caps: Vec<(usize, bool, Vec<Option<Cap>>)>,
    cuts: Vec<Cut>,
    filler: Option<(Vec<V2>, (usize, usize))>,
    /// A corner of two walls, not two ends at a wall that runs on.
    corner: bool,
}

static THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Sets the kernel thread count; 0 means `DDC_THREADS` or the available count (at most 8).
/// Does not affect the result: it is bit-for-bit identical for any thread count.
pub fn set_threads(n: usize) {
    THREADS.store(n, std::sync::atomic::Ordering::Relaxed);
}

thread_local! {
    static FORCED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Runs `f` with the loops of this thread on `n` threads, past the budget of the process: for
/// tests and measurements, which must not change the count of the threads beside them.
pub fn on_threads<R>(n: usize, f: impl FnOnce() -> R) -> R {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            FORCED.set(self.0);
        }
    }
    let _restore = Restore(FORCED.replace(n));
    f()
}

/// Current kernel thread count.
pub fn threads() -> usize {
    match FORCED.get() {
        0 => {}
        n => return n,
    }
    match THREADS.load(std::sync::atomic::Ordering::Relaxed) {
        0 => std::env::var("DDC_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map_or(1, |n| n.get())
                    .min(8)
            })
            .max(1),
        n => n,
    }
}

/// Chunked map across threads; the result order equals the input order for any
/// thread count, so the output is bit-for-bit identical.
pub fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let n = threads();
    if n <= 1 || items.len() < 512 {
        return items.iter().map(f).collect();
    }
    let chunk = items.len().div_ceil(n);
    let f = &f;
    // workers see the caller's cancel token (it is per thread)
    let tok = crate::cancel::current();
    let tok = tok.as_ref();
    std::thread::scope(|sc| {
        let hs: Vec<_> = items
            .chunks(chunk)
            .map(|c| {
                sc.spawn(move || crate::cancel::adopt(tok, || c.iter().map(f).collect::<Vec<R>>()))
            })
            .collect();
        // A worker-thread panic is a panic of f; a sequential pass would raise the same one.
        hs.into_iter()
            .flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

/// Wall bounding box over the extreme faces, expanded by the tolerance.
pub(crate) fn strip_box(s: &Strip, tol: Tol) -> Bbox {
    let bounds = s.bounds();
    let (lo, hi) = (bounds[0], bounds[bounds.len() - 1]);
    let n = s.normal();
    bbox_of(
        &[s.a + n * lo, s.a + n * hi, s.b + n * lo, s.b + n * hi],
        2.0 * tol.length,
    )
}

fn solve_node(
    strips: &[Strip],
    cand: &[usize],
    group: &[(usize, bool)],
    node: V2,
    tol: Tol,
) -> Result<NodeOut, JoinError> {
    let mut out = NodeOut {
        caps: vec![],
        cuts: vec![],
        filler: None,
        corner: false,
    };
    if group.len() == 1 {
        let (i, at_b) = group[0];
        if let Some(t) = tee(strips, cand, None, i, node, tol) {
            out.caps
                .push((i, at_b, t.caps.into_iter().map(Some).collect()));
            out.cuts.extend(t.cuts);
        }
        return Ok(out);
    }
    // Node inside another wall (X after splitting): each end abuts the host as a T.
    let tees: Option<Vec<Tee>> = group
        .iter()
        .map(|&(i, _)| tee(strips, cand, None, i, node, tol))
        .collect();
    if let Some(tees) = tees {
        for (&(i, at_b), t) in group.iter().zip(tees) {
            out.caps
                .push((i, at_b, t.caps.into_iter().map(Some).collect()));
            out.cuts.extend(t.cuts);
        }
        return Ok(out);
    }
    if let Some(cs) = continuation_tee(strips, cand, group, node, tol) {
        out.caps = cs;
        return Ok(out);
    }
    let node_ends = node_frames(strips, group);
    let n = node_ends.len();
    if n == 2 && node_ends[0].t.cross(node_ends[1].t).abs() > tol.angle {
        return corner_node(strips, &node_ends, node, tol);
    }
    let (out, left) = star_node(strips, &node_ends, node, tol)?;
    let tee = if n >= 3 { thin_tee(strips, &node_ends, &left, node, tol) } else { None };
    Ok(tee.unwrap_or(out))
}

/// Joint of ends that all run to the node, with a filler between three or more, and the meetings
/// of their faces.
fn star_node(strips: &[Strip], node_ends: &[End], node: V2, tol: Tol) -> Result<(NodeOut, Vec<V2>), JoinError> {
    let mut out = NodeOut { caps: vec![], cuts: vec![], filler: None, corner: false };
    let n = node_ends.len();
    // left[j]: face smax of end j meets face smin of the next end counterclockwise.
    let mut left = Vec::with_capacity(n);
    let mut far = vec![];
    for j in 0..n {
        let (e, f) = (&node_ends[j], &node_ends[(j + 1) % n]);
        let cross = e.t.cross(f.t);
        let p = if cross.abs() <= tol.angle {
            if e.t.x * f.t.x + e.t.y * f.t.y > 0.0 {
                return Err(JoinError::Overlapping {
                    a: e.strip,
                    b: f.strip,
                });
            }
            node + e.n * e.smax // straight continuation: square end along the normal
        } else {
            let p = intersect(
                node + e.n * e.smax,
                e.t,
                node + f.n * f.smin,
                f.t,
                tol.angle,
            )
            .ok_or(JoinError::NearlyParallel {
                a: e.strip,
                b: f.strip,
            })?;
            let limit = MITER_LIMIT * (e.smax - e.smin + f.smax - f.smin);
            if e.t.dot(f.t) < 0.0 && (p - node).len() > limit {
                far.push(j);
            }
            p
        };
        left.push(p);
    }
    for j in far {
        left[j] = flat_meeting(strips, node_ends, &left, j, node, tol);
    }
    if n >= 3 {
        mend(strips, node_ends, &mut left, node, tol);
    }
    for j in 0..n {
        let right = left[(j + n - 1) % n];
        let e = &node_ends[j];
        let d = left[j] - right;
        let cap = if d.len() <= tol.length {
            Cap { p: node, d: e.n }
        } else {
            Cap { p: right, d }
        };
        let l = strips[e.strip].layers.len();
        out.caps.push((e.strip, e.at_b, vec![Some(cap); l]));
    }
    if n >= 3 {
        let area = crate::profile::signed_area(&left);
        if area.abs() > tol.length * tol.length {
            let ring = without_spikes(left.clone(), tol);
            out.filler = Some((ring, filler_owner(strips, node_ends)));
        }
    }
    Ok((out, left))
}

/// Where the faces of end `j` and the next one meet when they are nearly in line and cross too far
/// off: at one of the two faces, on the line that halves the angle, square to the wall, or in line
/// with the neighbouring meetings. Which fits depends on the side of the axis the walls lie on, so
/// the one is taken that leaves the least covered twice or not at all, and of equals the least
/// material. The far crossing stays if it covers better and every outline is sound with it.
fn flat_meeting(strips: &[Strip], ends: &[End], left: &[V2], j: usize, node: V2, tol: Tol) -> V2 {
    const SAME: f64 = 1e-6; // m²
    let n = ends.len();
    let (e, f) = (&ends[j], &ends[(j + 1) % n]);
    let mut at: Vec<V2> = left.iter().map(|&p| p - node).collect();
    let kept = sound(strips, ends, &at, 0.0, tol);
    let limit = if kept { Share::of(ends, &end_lines(ends, &at, tol), &at, &[]).wrong() + SAME } else { f64::INFINITY };
    let places = near_places(ends, &at, j, tol);
    let reach = MITER_LIMIT * (e.smax - e.smin + f.smax - f.smin);
    let mut best: Option<((f64, f64), V2)> = None;
    let outer = usize::from(e.smax < -f.smin);
    for (i, p) in places.into_iter().enumerate().filter_map(|(i, p)| Some((i, p?))) {
        at[j] = p;
        let steep = if i == outer { 0.0 } else { 0.1 };
        if (i != outer && p.len() > reach) || !sound(strips, ends, &at, steep, tol) {
            continue;
        }
        let s = Share::of(ends, &end_lines(ends, &at, tol), &at, &[]);
        let key = ((s.wrong() / SAME).round(), s.stuff);
        if s.wrong() <= limit && best.is_none_or(|b| key < b.0) {
            best = Some((key, p));
        }
    }
    match (best, places[outer]) {
        (Some((_, p)), _) => node + p,
        (None, Some(p)) if !kept => node + p,
        _ => left[j],
    }
}

/// The places of [`flat_meeting`] for end `j` and the next one, `left` relative to the node.
fn near_places(ends: &[End], left: &[V2], j: usize, tol: Tol) -> [Option<V2>; 6] {
    let n = ends.len();
    let (e, f) = (&ends[j], &ends[(j + 1) % n]);
    let zero = V2 { x: 0.0, y: 0.0 };
    let w = e.t - f.t;
    let halving = |x: &End, s: f64| intersect(x.n * s, x.t, zero, V2 { x: -w.y, y: w.x }, tol.angle);
    let (before, after) = (left[(j + n - 1) % n], left[(j + 1) % n]);
    let in_line = |x: &End, s: f64| {
        let d = after - before;
        (d.len() > tol.length).then(|| intersect(x.n * s, x.t, before, d, tol.angle)).flatten()
    };
    [
        halving(e, e.smax),
        halving(f, f.smin),
        Some(e.n * e.smax),
        Some(f.n * f.smin),
        in_line(e, e.smax),
        in_line(f, f.smin),
    ]
}

/// Moves one meeting of two walls at a blunt angle to a place near the node when the outline of the
/// node or of a wall is not sound: two thin walls between two thick ones may meet behind the line
/// of a thick one, and the filler then crosses itself. Without a sound place nothing moves.
fn mend(strips: &[Strip], ends: &[End], left: &mut [V2], node: V2, tol: Tol) {
    let n = ends.len();
    let at: Vec<V2> = left.iter().map(|&p| p - node).collect();
    if sound(strips, ends, &at, 0.0, tol) {
        return;
    }
    let mut best: Option<((f64, f64), usize, V2)> = None;
    for j in 0..n {
        let (e, f) = (&ends[j], &ends[(j + 1) % n]);
        if e.t.dot(f.t) >= 0.0 {
            continue;
        }
        let reach = MITER_LIMIT * (e.smax - e.smin + f.smax - f.smin);
        for p in near_places(ends, &at, j, tol).into_iter().flatten().filter(|p| p.len() <= reach) {
            let mut to = at.clone();
            to[j] = p;
            if !sound(strips, ends, &to, 0.1, tol) {
                continue;
            }
            let s = Share::of(ends, &end_lines(ends, &to, tol), &to, &[]);
            let key = ((s.wrong() / 1e-6).round(), s.stuff);
            if best.is_none_or(|b| key < b.0) {
                best = Some((key, j, p));
            }
        }
    }
    if let Some((_, j, p)) = best {
        left[j] = node + p;
    }
}

/// One wall of the node stops at the face of a neighbour no thinner than itself, and the others
/// make the joint without it: with all faces meeting, a thin wall that leaves an outside corner
/// takes the corner of the thick ones away. `left` are the meetings of the joint of all; `None`
/// when that one is as good.
fn thin_tee(strips: &[Strip], ends: &[End], left: &[V2], node: V2, tol: Tol) -> Option<NodeOut> {
    const WORTH: f64 = 1e-3; // m²
    let at: Vec<V2> = left.iter().map(|&p| p - node).collect();
    let tips = tips(ends, tol);
    let now = Share::of(ends, &end_lines(ends, &at, tol), &at, &tips).wrong();
    if now <= WORTH {
        return None;
    }
    let mut best: Option<(f64, NodeOut)> = None;
    for k in 0..ends.len() {
        let mut all = ends.to_vec();
        let own = all.remove(k);
        let Some((_, at)) = joint_without(strips, &all, node, tol) else { continue };
        let mut lines = end_lines(&all, &at, tol);
        all.push(own);
        for h in 0..lines.len() {
            let Some((cap, line)) = stop_at(strips, &own, &all[h], lines[h], tol) else { continue };
            lines.push(line);
            let wrong = Share::of(&all, &lines, &at, &tips).wrong();
            lines.pop();
            if wrong + WORTH >= now || best.as_ref().is_some_and(|b| wrong + 1e-6 >= b.0) {
                continue;
            }
            let Some((mut out, _)) = joint_without(strips, &all[..lines.len()], node, tol) else { continue };
            let cap = Cap { p: node + cap.p, d: cap.d };
            out.caps.push((own.strip, own.at_b, vec![Some(cap); strips[own.strip].layers.len()]));
            best = Some((wrong, out));
        }
    }
    best.map(|b| b.1)
}

/// Joint of the ends that stay when one stops at a face, and its meetings relative to the node.
fn joint_without(strips: &[Strip], ends: &[End], node: V2, tol: Tol) -> Option<(NodeOut, Vec<V2>)> {
    let (out, at) = match ends {
        [e, f] if e.t.cross(f.t).abs() > tol.angle => {
            let (s, t) = (&strips[e.strip], &strips[f.strip]);
            // a mitre leaves a notch where only the higher wall stands
            if covers(s, t, tol) || covers(t, s, tol) {
                return None;
            }
            let meet = |x: &End, y: &End| intersect(x.n * x.smax, x.t, y.n * y.smin, y.t, tol.angle);
            let at = vec![meet(e, f)?, meet(f, e)?];
            let limit = MITER_LIMIT * (e.smax - e.smin + f.smax - f.smin);
            if at.iter().any(|p| p.len() > limit) {
                return None;
            }
            (corner_node(strips, ends, node, tol).ok()?, at)
        }
        _ => {
            let (out, left) = star_node(strips, ends, node, tol).ok()?;
            (out, left.iter().map(|&p| p - node).collect())
        }
    };
    sound(strips, ends, &at, 0.0, tol).then_some((out, at))
}

/// The end of `own` at the near face of `host`, whose own end is the line `end`, as a cap and as an
/// end line, relative to the node: both faces of `own` must reach that face where it stands.
fn stop_at(strips: &[Strip], own: &End, host: &End, end: (V2, V2), tol: Tol) -> Option<(Cap, (V2, V2))> {
    let (s, t) = (&strips[own.strip], &strips[host.strip]);
    let (thin, thick) = (own.smax - own.smin, host.smax - host.smin);
    let side = own.t.dot(host.n);
    let high = t.base <= s.base + tol.length && t.base + t.height >= s.base + s.height - tol.length;
    let inside = host.smin <= tol.length && host.smax >= -tol.length;
    if thin > thick + tol.length || side.abs() <= tol.angle || !high || !inside {
        return None;
    }
    let face = host.n * if side > 0.0 { host.smax } else { host.smin };
    let from = intersect(face, host.t, end.0, end.1, tol.angle)?;
    let at = |o: f64| {
        let p = intersect(own.n * o, own.t, face, host.t, tol.angle)?;
        let stands = (p - from).dot(host.t) >= -tol.length && p.dot(host.t) < t.length() - tol.length;
        let near = p.dot(own.t) < s.length() - tol.length && p.len() <= MITER_LIMIT * (thin + thick);
        (stands && near).then_some(p)
    };
    let (lo, hi) = (at(own.smin)?, at(own.smax)?);
    let p = if lo.len() > hi.len() { lo } else { hi };
    Some((Cap { p: face, d: host.t }, (p, hi - lo)))
}

/// What lies outside the square ends of two walls whose outside faces meet behind the node of both.
fn tips(ends: &[End], tol: Tol) -> Vec<Vec<V2>> {
    let mut out = vec![];
    for (i, a) in ends.iter().enumerate() {
        for (j, b) in ends.iter().enumerate() {
            if i == j || a.smax <= tol.length || b.smin >= -tol.length {
                continue;
            }
            let (p, q) = (a.n * a.smax, b.n * b.smin);
            let limit = MITER_LIMIT * (a.smax - a.smin + b.smax - b.smin);
            if let Some(x) = intersect(p, a.t, q, b.t, tol.angle) {
                if x.dot(a.t) <= 0.0 && x.dot(b.t) <= 0.0 && x.len() <= limit {
                    out.push(vec![V2 { x: 0.0, y: 0.0 }, p, x, q]);
                }
            }
        }
    }
    out
}

/// End lines of the walls for the meetings `left`, relative to the node: a point and the direction
/// from the right face to the left one.
fn end_lines(ends: &[End], left: &[V2], tol: Tol) -> Vec<(V2, V2)> {
    let n = ends.len();
    let line = |(i, e): (usize, &End)| {
        let right = left[(i + n - 1) % n];
        let d = left[i] - right;
        if d.len() <= tol.length { (V2 { x: 0.0, y: 0.0 }, e.n) } else { (right, d) }
    };
    ends.iter().enumerate().map(line).collect()
}

/// With the meetings `left`, relative to the node, every end line crosses both faces of its wall
/// before the far end and is not turned round (its share across the wall is over `across`), and the
/// filler is a counterclockwise ring that does not cross itself.
fn sound(strips: &[Strip], ends: &[End], left: &[V2], across: f64, tol: Tol) -> bool {
    let n = ends.len();
    let lines = ends.iter().enumerate().all(|(i, e)| {
        let right = left[(i + n - 1) % n];
        let d = left[i] - right;
        let short = d.len() <= tol.length;
        let (p, d) = if short { (V2 { x: 0.0, y: 0.0 }, e.n) } else { (right, d) };
        let len = strips[e.strip].length() - tol.length;
        d.dot(e.n) > across * d.len()
            && [e.smin, e.smax]
                .iter()
                .all(|&s| intersect(e.n * s, e.t, p, d, tol.angle).is_some_and(|x| x.dot(e.t) < len))
    });
    lines && !crossed(left) && crate::profile::signed_area(left) >= -tol.length * tol.length
}

/// How the walls of a node and the filler `left` share the ground, in m².
struct Share {
    /// covered more than once
    twice: f64,
    /// in a wall on its side of the node, but covered by nothing
    open: f64,
    /// all material, up to a constant of the node
    stuff: f64,
}

impl Share {
    fn wrong(&self) -> f64 {
        self.twice + self.open
    }

    /// `left`, the ring of the filler, and the end lines relative to the node, `sound`; `tips` are
    /// convex rings to be covered besides the walls.
    fn of(ends: &[End], lines: &[(V2, V2)], left: &[V2], tips: &[Vec<V2>]) -> Self {
        let n = ends.len();
        let wide = ends.iter().fold(0.0, |m: f64, e| m.max(e.smin.abs()).max(e.smax.abs()));
        let far = left.iter().chain(lines.iter().map(|l| &l.0)).fold(0.0, |m: f64, p| m.max(p.len())) + 4.0 * wide;
        let (mut walls, mut cut_off) = (vec![], vec![]);
        for (e, &(p, d)) in ends.iter().zip(lines) {
            let strip = |from: f64| {
                [(from, e.smin), (far, e.smin), (far, e.smax), (from, e.smax)].map(|(u, v)| e.t * u + e.n * v)
            };
            walls.push(left_of(&strip(-far), p, -d));
            cut_off.push(left_of(&strip(0.0), p, d));
        }
        // rings apart from each other: the ground of the walls, what two of them cover, what none does
        let (mut ground, mut twice, mut open) = (vec![], vec![], vec![]);
        for i in 0..n {
            let mut new = vec![walls[i].clone()];
            for w in &walls[..i] {
                let both = twice.iter().fold(vec![within(&walls[i], w)], |rest, t: &Vec<V2>| without(rest, t));
                twice.extend(both);
                new = without(new, w);
            }
            ground.extend(new);
            let covers = walls.iter().chain(&cut_off[..i]);
            open.extend(covers.fold(vec![cut_off[i].clone()], |rest, c| without(rest, c)));
        }
        for (i, t) in tips.iter().enumerate() {
            let covers = walls.iter().chain(&cut_off).chain(&tips[..i]);
            open.extend(covers.fold(vec![t.clone()], |rest, c| without(rest, c)));
        }
        let area = |r: &[V2]| crate::profile::signed_area(r).abs();
        let all = |rs: &[Vec<V2>]| rs.iter().map(|r| area(r)).sum::<f64>();
        let filled = |rs: &[Vec<V2>]| rs.iter().map(|r| area(&within(left, r))).sum::<f64>();
        Self {
            twice: all(&twice) + filled(&ground) - filled(&twice),
            open: all(&open) - filled(&open),
            stuff: area(left) + ends.iter().zip(&walls).map(|(e, w)| area(w) - far * (e.smax - e.smin)).sum::<f64>(),
        }
    }
}

/// The part of a ring on the left of the line `p`, `d`.
fn left_of(ring: &[V2], p: V2, d: V2) -> Vec<V2> {
    let mut out = Vec::with_capacity(ring.len() + 1);
    for (i, &a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        let (sa, sb) = (d.cross(a - p), d.cross(b - p));
        if sa >= 0.0 {
            out.push(a);
        }
        if sa * sb < 0.0 {
            out.push(a + (b - a) * (sa / (sa - sb)));
        }
    }
    out
}

/// The edges of a convex ring as point and direction; none if it has no area.
fn edges(convex: &[V2]) -> Vec<(V2, V2)> {
    if crate::profile::signed_area(convex).abs() <= 1e-12 {
        return vec![];
    }
    let next = convex.iter().cycle().skip(1);
    // two corners in one place give no direction
    convex.iter().zip(next).map(|(&a, &b)| (a, b - a)).filter(|(_, d)| d.len() > 1e-9).collect()
}

/// The part of a ring inside a convex counterclockwise one.
fn within(ring: &[V2], convex: &[V2]) -> Vec<V2> {
    let sides = edges(convex);
    if sides.is_empty() {
        return vec![];
    }
    sides.into_iter().fold(ring.to_vec(), |r, (p, d)| left_of(&r, p, d))
}

/// Convex rings less a convex counterclockwise one, in convex parts apart from each other.
fn without(rings: Vec<Vec<V2>>, convex: &[V2]) -> Vec<Vec<V2>> {
    let sides = edges(convex);
    if sides.is_empty() {
        return rings;
    }
    let mut out = vec![];
    for mut r in rings {
        for &(p, d) in &sides {
            let outside = left_of(&r, p, -d);
            if crate::profile::signed_area(&outside).abs() > 1e-12 {
                out.push(outside);
            }
            r = left_of(&r, p, d);
        }
    }
    out
}

/// The ring less the corners where it turns straight back: a meeting in line with its neighbours may
/// lie beyond one of them, and a body on such a ring does not close.
fn without_spikes(mut ring: Vec<V2>, tol: Tol) -> Vec<V2> {
    let back = |r: &[V2], i: usize| {
        let (d, e) = (r[i] - r[(i + r.len() - 1) % r.len()], r[(i + 1) % r.len()] - r[i]);
        d.dot(e) <= 0.0 && d.cross(e).abs() <= tol.length * d.len().max(e.len())
    };
    while let Some(i) = (0..ring.len()).find(|&i| ring.len() > 3 && back(&ring, i)) {
        ring.remove(i);
    }
    ring
}

/// Two edges of the ring cross.
fn crossed(r: &[V2]) -> bool {
    let n = r.len();
    let sides = |a: V2, b: V2, p: V2, q: V2| (b - a).cross(p - a) * (b - a).cross(q - a) < 0.0;
    (0..n).any(|i| {
        (i + 2..n).filter(|j| (j + 1) % n != i).any(|j| {
            let (a, b, p, q) = (r[i], r[(i + 1) % n], r[j], r[(j + 1) % n]);
            sides(a, b, p, q) && sides(p, q, a, b)
        })
    })
}

/// The ends of a node counterclockwise.
fn node_frames(strips: &[Strip], group: &[(usize, bool)]) -> Vec<End> {
    let mut out: Vec<End> = group
        .iter()
        .map(|&(i, at_b)| end_frame(strips, i, at_b))
        .collect();
    out.sort_by(|x, y| {
        let (ax, ay) = (x.t.y.atan2(x.t.x), y.t.y.atan2(y.t.x));
        ax.partial_cmp(&ay).unwrap_or(Ordering::Equal)
    });
    out
}

/// Corner of the two ends `ends`; `node` is the crossing of their axes.
fn corner_node(strips: &[Strip], ends: &[End], node: V2, tol: Tol) -> Result<NodeOut, JoinError> {
    let (e, f) = (&ends[0], &ends[1]);
    let ([ce, cf], fill) = corner_caps(strips, e, f, node, tol)?;
    Ok(NodeOut {
        caps: vec![(e.strip, e.at_b, ce), (f.strip, f.at_b, cf)],
        cuts: vec![],
        filler: fill.map(|r| (r, filler_owner(strips, ends))),
        corner: true,
    })
}

/// Settings of the two ends of a corner. With none chosen, a wall that covers the height of the
/// other and more runs through it: a mitre leaves a notch where only that wall stands. Two walls
/// of several layers keep the corner their layers turn, see [`step`]. So do two walls whose ends
/// would lie farther from the node than a mitre may: nearly in line, a thin wall runs past a
/// thick one without covering it, or is cut off before it gets there, and leaves a hole.
/// Also tells whether the wall was found to run through: its end is then within that limit.
fn corner_prefs(
    strips: &[Strip],
    ends: [(usize, bool); 2],
    chosen: [Option<EndPrefs>; 2],
    out: &NodeOut,
    node: V2,
    tol: Tol,
) -> ([Option<EndPrefs>; 2], bool) {
    let [s, t] = ends.map(|e| &strips[e.0]);
    let set = chosen.iter().flatten().any(|p| p.kind != JoinKind::Turn);
    if !out.corner || set || (s.layers.len() > 1 && t.layers.len() > 1) {
        return (chosen, false);
    }
    let through = Some(EndPrefs { kind: JoinKind::Butt, allowed: true });
    let frames = ends.map(|e| end_frame(strips, e.0, e.1));
    let meet = |x: &End, y: &End| {
        let limit = MITER_LIMIT * (x.smax - x.smin + y.smax - y.smin);
        [x, y].into_iter().zip(butt_caps(x, y, node)).all(|(e, c)| {
            let caps = vec![Some(c); strips[e.strip].layers.len()];
            caps_ok(strips, e, node, &caps, limit, tol)
        })
    };
    match (covers(s, t, tol), covers(t, s, tol)) {
        (true, false) if meet(&frames[0], &frames[1]) => ([through, None], true),
        (false, true) if meet(&frames[1], &frames[0]) => ([None, through], true),
        _ => (chosen, false),
    }
}

/// A corner nearly in line of walls of unequal height, one or both of several layers, where the
/// higher one cannot run over the lower one: all layers end at one mitre. Turned layer by layer, the
/// higher wall may lose what only the lower one gets.
fn one_line(strips: &[Strip], ends: [(usize, bool); 2], chosen: [Option<EndPrefs>; 2], node: V2, tol: Tol, mut out: NodeOut) -> NodeOut {
    let [s, t] = ends.map(|e| &strips[e.0]);
    let set = chosen.iter().flatten().any(|p| p.kind != JoinKind::Turn);
    let layered = s.layers.len() > 1 || t.layers.len() > 1;
    if !out.corner || out.filler.is_some() || set || !layered || !(covers(s, t, tol) || covers(t, s, tol)) {
        return out;
    }
    if run_over(strips, ends, node, tol).is_some() {
        return out;
    }
    let [e, f] = ends.map(|e| end_frame(strips, e.0, e.1));
    let meet = |a: f64, b: f64| intersect(node + e.n * a, e.t, node + f.n * b, f.t, tol.angle);
    let (Some(p), Some(q)) = (meet(e.smax, f.smin), meet(e.smin, f.smax)) else { return out };
    let limit = MITER_LIMIT * (e.smax - e.smin + f.smax - f.smin);
    let line = |x: &End| vec![Some(Cap { p, d: q - p }); strips[x.strip].layers.len()];
    if [&e, &f].into_iter().all(|x| caps_ok(strips, x, node, &line(x), limit, tol)) {
        out.caps = [&e, &f].map(|x| (x.strip, x.at_b, line(x))).to_vec();
    }
    out
}

/// `x` stands over the whole height of `y` and more.
fn covers(x: &Strip, y: &Strip, tol: Tol) -> bool {
    x.base <= y.base + tol.length
        && x.base + x.height >= y.base + y.height - tol.length
        && x.height > y.height + tol.length
}

/// Of two walls of several layers the higher one, if it runs over the lower one at their corner.
pub(crate) fn over(x: &Strip, y: &Strip, tol: Tol) -> bool {
    x.layers.len() > 1 && y.layers.len() > 1 && covers(x, y, tol)
}

/// The end of the higher of two layered walls at the far face of the lower one, unless that is
/// farther from the node than a mitre may reach: then both keep one mitre, see [`one_line`].
fn run_over(strips: &[Strip], ends: [(usize, bool); 2], node: V2, tol: Tol) -> Option<((usize, bool), Cap)> {
    let [s, t] = ends.map(|e| &strips[e.0]);
    let (high, low) = match (over(s, t, tol), over(t, s, tol)) {
        (true, _) => (ends[0], ends[1]),
        (_, true) => (ends[1], ends[0]),
        _ => return None,
    };
    let (h, l) = (end_frame(strips, high.0, high.1), end_frame(strips, low.0, low.1));
    let cap = Cap { p: node + l.n * face_toward(&l, -h.t), d: l.t };
    let limit = MITER_LIMIT * (h.smax - h.smin + l.smax - l.smin);
    let caps = vec![Some(cap); strips[high.0].layers.len()];
    caps_ok(strips, &h, node, &caps, limit, tol).then_some((high, cap))
}

/// A corner of layered walls of unequal height: the higher wall runs to the far face of the lower
/// one, which keeps its mitre. Over the height both have, `crossing::corner_cuts` gives the
/// higher wall its mitre back.
fn step(strips: &[Strip], ends: [(usize, bool); 2], chosen: [Option<EndPrefs>; 2], node: V2, tol: Tol, mut out: NodeOut) -> NodeOut {
    if !out.corner || out.filler.is_some() || chosen.iter().any(Option::is_some) {
        return out;
    }
    let Some((high, cap)) = run_over(strips, ends, node, tol) else { return out };
    for c in out.caps.iter_mut().filter(|c| (c.0, c.1) == high) {
        c.2.iter_mut().for_each(|x| *x = Some(cap));
    }
    out
}

/// The corner that both ends run past, each ending inside the other wall: the crossing of the axes.
/// Taken as two T joins, each end would be cut at the other wall's face and the corner left empty.
fn passed_corner(strips: &[Strip], e: (usize, bool), f: (usize, bool), tol: Tol) -> Option<V2> {
    if stacked(&strips[e.0], &strips[f.0], tol) {
        return None;
    }
    let point = |(i, at_b): (usize, bool)| if at_b { strips[i].b } else { strips[i].a };
    let (fe, ff) = (end_frame(strips, e.0, e.1), end_frame(strips, f.0, f.1));
    let (pe, pf) = (point(e), point(f));
    let x = intersect(pe, fe.t, pf, ff.t, tol.angle)?;
    let past = |p: V2, own: &End, other: &End| {
        let (run, off) = ((x - p).dot(own.t), (p - x).dot(other.n));
        run > tol.length
            && run < strips[own.strip].length() - tol.length
            && off >= other.smin - tol.length
            && off <= other.smax + tol.length
    };
    (past(pe, &fe, &ff) && past(pf, &ff, &fe)).then_some(x)
}

type CornerOut = ([Vec<Option<Cap>>; 2], Option<Vec<V2>>);

/// Overshoot of the end past the node along the wall (over the extreme faces); negative means the end stops before the node.
fn reach(e: &End, c: Option<Cap>, node: V2, tol: Tol) -> f64 {
    let Some(c) = c else { return 0.0 };
    [e.smin, e.smax]
        .iter()
        .map(|&s| {
            let p0 = node + e.n * s;
            intersect(p0, e.t, c.p, c.d, tol.angle).map_or(f64::INFINITY, |x| -(x - p0).dot(e.t))
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// The end runs past the node farther than a join may take it.
fn overshoots(e: &End, c: Option<Cap>, node: V2, tol: Tol) -> bool {
    reach(e, c, node, tol) > REACH_K * (e.smax - e.smin) + tol.length
}

/// Butt ends of a corner: the main wall `e` runs to the far face of `f`, which ends at the near face of `e`.
fn butt_caps(e: &End, f: &End, node: V2) -> [Cap; 2] {
    [
        Cap { p: node + f.n * face_toward(f, -e.t), d: f.t },
        Cap { p: node + e.n * face_toward(e, f.t), d: e.t },
    ]
}

/// The face `of` facing direction `dir` (largest projection of the offset onto `dir`).
fn face_toward(of: &End, dir: V2) -> f64 {
    if (of.n * of.smax).dot(dir) >= (of.n * of.smin).dot(dir) {
        of.smax
    } else {
        of.smin
    }
}

/// Square ends of a corner: the main wall `e` runs to the far face of `f` (no farther than `REACH_K`·t),
/// the second wall `f` runs to the near face of `e`.
fn square_caps(e: &End, f: &End, node: V2, tol: Tol) -> [Cap; 2] {
    let along = |a: &End, other: &End, s: f64, lim: f64| {
        let x = intersect(node, a.t, node + other.n * s, other.t, tol.angle).unwrap_or(node);
        (x - node).dot(a.t).clamp(-lim, lim)
    };
    let te = e.smax - e.smin;
    let tf = f.smax - f.smin;
    let ce = along(e, f, face_toward(f, -e.t), REACH_K * te).min(0.0);
    let cf = along(f, e, face_toward(e, f.t), REACH_K * tf).max(0.0);
    [
        Cap {
            p: node + e.t * ce,
            d: e.n,
        },
        Cap {
            p: node + f.t * cf,
            d: f.n,
        },
    ]
}

/// Corner override for two walls: join type of the main wall and the overshoot limit at an acute angle.
/// `met`: `corner_prefs` found the ends to meet, a thin wall may run through a much thicker one.
#[allow(clippy::too_many_arguments)]
fn corner_override(
    strips: &[Strip],
    e: (usize, bool),
    f: (usize, bool),
    pe: Option<EndPrefs>,
    pf: Option<EndPrefs>,
    met: bool,
    node: V2,
    tol: Tol,
    mut out: NodeOut,
) -> NodeOut {
    let (fe, ff) = (end_frame(strips, e.0, e.1), end_frame(strips, f.0, f.1));
    if fe.t.cross(ff.t).abs() <= tol.angle {
        return out;
    }
    // the main wall is the end with an explicit "butt"/"square" type; with both, the lower index
    let pick = |p: Option<EndPrefs>| p.map(|p| p.kind).filter(|k| !matches!(k, JoinKind::Miter | JoinKind::Turn));
    let (prim, sec, kind) = match (pick(pe), pick(pf)) {
        (Some(k), _) => (&fe, &ff, Some(k)),
        (None, Some(k)) => (&ff, &fe, Some(k)),
        _ => (&fe, &ff, None),
    };
    let cur = |end: &End| {
        out.caps
            .iter()
            .find(|c| c.0 == end.strip && c.1 == end.at_b)
            .map(|c| c.2.clone())
    };
    let n_of = |end: &End| strips[end.strip].layers.len();
    let mut caps: [Vec<Option<Cap>>; 2] = match kind {
        Some(JoinKind::Butt) => {
            let [cp, cs] = butt_caps(prim, sec, node);
            [vec![Some(cp); n_of(prim)], vec![Some(cs); n_of(sec)]]
        }
        Some(_) => {
            let [a, b] = square_caps(prim, sec, node, tol);
            [vec![Some(a); n_of(prim)], vec![Some(b); n_of(sec)]]
        }
        None => match (cur(prim), cur(sec)) {
            (Some(a), Some(b)) => [a, b],
            _ => return out,
        },
    };
    let over = |end: &End, cs: &[Option<Cap>]| cs.iter().any(|&c| overshoots(end, c, node, tol));
    let mut changed = kind.is_some();
    // overshoot of an explicit join is capped at REACH_K·t (the default join is capped by the node solver)
    if kind.is_some() && !met && (over(prim, &caps[0]) || over(sec, &caps[1])) {
        let [a, b] = square_caps(prim, sec, node, tol);
        caps = [vec![Some(a); n_of(prim)], vec![Some(b); n_of(sec)]];
        changed = true;
    }
    if !changed {
        return out;
    }
    let [cp, cs] = caps;
    out.caps = vec![(prim.strip, prim.at_b, cp), (sec.strip, sec.at_b, cs)];
    out.cuts.clear();
    out.filler = None;
    out
}

/// Owner of a node filler: the most important layer, ties broken by the higher wall (the filler is
/// as high as its owner), then by lower indices.
fn filler_owner(strips: &[Strip], ends: &[End]) -> (usize, usize) {
    ends.iter()
        .flat_map(|e| {
            strips[e.strip]
                .layers
                .iter()
                .enumerate()
                .map(move |(h, l)| (l.priority, e.strip, h))
        })
        .min_by(|x, y| {
            let h = |s: usize| strips[s].height;
            y.0.cmp(&x.0).then(h(y.1).total_cmp(&h(x.1))).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2))
        })
        .map(|(_, s, h)| (s, h))
        .unwrap_or((ends[0].strip, 0))
}

/// A node of 3+ ends where two ends are a straight continuation of one wall (the wall was split at the
/// abutment point): the remaining ends abut it as T joins, no filler. The host is the virtual
/// union of the two halves; host cuts become the ends of the halves, per layer.
fn continuation_tee(
    strips: &[Strip],
    cand: &[usize],
    group: &[(usize, bool)],
    node: V2,
    tol: Tol,
) -> Option<Vec<(usize, bool, Vec<Option<Cap>>)>> {
    if group.len() < 3 {
        return None;
    }
    let same = |x: &Strip, y: &Strip| {
        let (bx, by) = (x.bounds(), y.bounds());
        bx.len() == by.len() && bx.iter().zip(&by).all(|(u, v)| (u - v).abs() <= tol.length)
    };
    // Pair: one end is b of the first half, the other is a of the second, directions coincide.
    let (pe, pf) = group.iter().enumerate().find_map(|(x, &(i, ib))| {
        let (y, _) = group.iter().enumerate().find(|&(_, &(j, jb))| {
            ib && !jb && j != i && {
                let (di, dj) = (strips[i].dir(), strips[j].dir());
                di.cross(dj).abs() <= tol.angle.max(1e-12)
                    && di.x * dj.x + di.y * dj.y > 0.0
                    && same(&strips[i], &strips[j])
            }
        })?;
        Some((x, y))
    })?;
    let (e, f) = (group[pe].0, group[pf].0);
    let virt = Strip {
        b: strips[f].b,
        ..strips[e].clone()
    };
    let d = strips[e].dir();
    let mut out = vec![];
    let mut cuts = vec![];
    for (k, &(g, gb)) in group.iter().enumerate() {
        if k == pe || k == pf {
            continue;
        }
        let t = tee(strips, cand, Some((e, &virt)), g, node, tol)?;
        if t.cuts.iter().any(|c| c.host != e) {
            return None;
        }
        out.push((g, gb, t.caps.into_iter().map(Some).collect()));
        cuts.extend(t.cuts);
    }
    let square = Cap {
        p: node,
        d: strips[e].normal(),
    };
    let l = strips[e].layers.len();
    let (mut ce, mut cf) = (vec![Some(square); l], vec![Some(square); l]);
    for h in 0..l {
        let at = |c: &Cap| {
            let p = intersect(node, d, c.p, c.d, tol.angle)?;
            Some(((p - node).x * d.x + (p - node).y * d.y, *c))
        };
        let lines: Vec<(f64, Cap)> = cuts
            .iter()
            .filter(|c| c.layer == h)
            .flat_map(|c| c.lines.iter())
            .map(at)
            .collect::<Option<_>>()?;
        if lines.is_empty() {
            continue;
        }
        // Half e lies before the node (t < 0), f after it.
        let lo = lines.iter().min_by(|x, y| x.0.total_cmp(&y.0))?;
        let hi = lines.iter().max_by(|x, y| x.0.total_cmp(&y.0))?;
        if !(lo.0 < -tol.length && hi.0 > tol.length) {
            return None;
        }
        ce[h] = Some(lo.1);
        cf[h] = Some(hi.1);
    }
    out.push((e, true, ce));
    out.push((f, false, cf));
    Some(out)
}

/// Through cut in a host layer made by the layers of the abutting wall `cutter` between lines `lines`.
struct Cut {
    host: usize,
    layer: usize,
    cutter: usize,
    lines: [Cap; 2],
}

struct Tee {
    caps: Vec<Cap>,
    cuts: Vec<Cut>,
}

/// Cuts layers into pieces at the cuts; cuts on one layer are ordered along the axis.
fn build_pieces(
    strips: &[Strip],
    caps: &[[Vec<Option<Cap>>; 2]],
    cuts: &[Cut],
    tol: Tol,
) -> Result<Vec<Vec<LayerPieces>>, JoinError> {
    let mut by_host: Vec<Vec<usize>> = vec![vec![]; strips.len()];
    for (k, c) in cuts.iter().enumerate() {
        by_host[c.host].push(k);
    }
    let idx: Vec<usize> = (0..strips.len()).collect();
    let one = |&si: &usize| -> Result<Vec<LayerPieces>, JoinError> {
        let s = &strips[si];
        let (d, n) = (s.dir(), s.normal());
        let bounds = s.bounds();
        let mut layers = Vec::with_capacity(s.layers.len());
        for h in 0..s.layers.len() {
            let mid = s.a + n * (0.5 * (bounds[h] + bounds[h + 1]));
            let along = |c: &Cap| {
                let p = intersect(mid, d, c.p, c.d, tol.angle).unwrap_or(mid);
                (p - s.a).x * d.x + (p - s.a).y * d.y
            };
            let mut mine: Vec<(f64, f64, Cap, Cap, usize)> = by_host[si]
                .iter()
                .map(|&k| &cuts[k])
                .filter(|c| c.layer == h)
                .map(|c| {
                    let (t0, t1) = (along(&c.lines[0]), along(&c.lines[1]));
                    if t0 <= t1 {
                        (t0, t1, c.lines[0], c.lines[1], c.cutter)
                    } else {
                        (t1, t0, c.lines[1], c.lines[0], c.cutter)
                    }
                })
                .collect();
            mine.sort_by(|x, y| {
                (x.0, x.4)
                    .partial_cmp(&(y.0, y.4))
                    .unwrap_or(Ordering::Equal)
            });
            for w in mine.windows(2) {
                if w[1].0 < w[0].1 - tol.length {
                    return Err(JoinError::CutOverlap {
                        strip: si,
                        layer: h,
                        a: w[0].4,
                        b: w[1].4,
                    });
                }
            }
            let mut pieces = vec![];
            let mut start = caps[si][0][h];
            for c in &mine {
                pieces.push([start, Some(c.2)]);
                start = Some(c.3);
            }
            pieces.push([start, caps[si][1][h]]);
            layers.push(pieces);
        }
        Ok(layers)
    };
    par_map(&idx, one).into_iter().collect()
}

/// Faces of a wall end in node coordinates by descending offset, and the layer indices between them.
fn frame_faces(s: &Strip, at_b: bool) -> (Vec<f64>, Vec<usize>) {
    let b = s.bounds();
    let l = s.layers.len();
    if at_b {
        (b.iter().map(|o| -o).collect(), (0..l).collect())
    } else {
        (b.iter().rev().copied().collect(), (0..l).rev().collect())
    }
}

/// Corner of two walls: the join path along the face-intersection lattice from corner (e.smax, f.smin)
/// to (e.smin, f.smax). A step along both is a miter; otherwise the less important layer butts against the other's face.
fn corner_caps(
    strips: &[Strip],
    e: &End,
    f: &End,
    node: V2,
    tol: Tol,
) -> Result<CornerOut, JoinError> {
    let err = JoinError::NearlyParallel {
        a: e.strip,
        b: f.strip,
    };
    if intersect(node, e.t, node, f.t, tol.angle).is_none() {
        return Err(err);
    }
    let (fe, le) = frame_faces(&strips[e.strip], e.at_b);
    let (mut ff, mut lf) = frame_faces(&strips[f.strip], f.at_b);
    ff.reverse();
    lf.reverse();
    let (pe, pf) = (&strips[e.strip].layers, &strips[f.strip].layers);
    let v = |i: usize, j: usize| {
        // Same directions as in the check above: the intersection exists.
        intersect(node + e.n * fe[i], e.t, node + f.n * ff[j], f.t, tol.angle).unwrap_or(node)
    };
    let mut ce = vec![None; le.len()];
    let mut cf = vec![None; lf.len()];
    let (mut i, mut j) = (0, 0);
    let mut path = vec![v(0, 0)];
    while i < le.len() || j < lf.len() {
        let (di, dj) = if i == le.len() {
            (0, 1)
        } else if j == lf.len() {
            (1, 0)
        } else {
            match pe[le[i]].priority.cmp(&pf[lf[j]].priority) {
                Ordering::Equal => (1, 1),
                Ordering::Less => (0, 1),
                Ordering::Greater => (1, 0),
            }
        };
        let (p, q) = (v(i, j), v(i + di, j + dj));
        let cap = Some(Cap { p, d: q - p });
        if di == 1 {
            ce[le[i]] = cap;
        }
        if dj == 1 {
            cf[lf[j]] = cap;
        }
        i += di;
        j += dj;
        path.push(v(i, j));
    }
    // A miter is acceptable if each end line crosses the faces of its layer before the far end of
    // the wall and no farther than MITER_LIMIT·(Te+Tf) from the node (no spikes at acute and shallow angles).
    let reach = MITER_LIMIT * (fe[0] - fe[fe.len() - 1] + ff[ff.len() - 1] - ff[0]).abs();
    let ok = |c: &[Vec<Option<Cap>>; 2]| {
        caps_ok(strips, e, node, &c[0], reach, tol) && caps_ok(strips, f, node, &c[1], reach, tol)
    };
    let lattice = [ce, cf];
    if ok(&lattice) {
        return Ok((lattice, None));
    }
    let all = |c: Cap| [vec![Some(c); le.len()], vec![Some(c); lf.len()]];
    // A single line through the extreme lattice corners (a common miter for all layers).
    let (first, last) = (path[0], path[path.len() - 1]);
    if (last - first).len() > tol.length {
        let m = all(Cap {
            p: first,
            d: last - first,
        });
        if ok(&m) {
            return Ok((m, None));
        }
    }
    // Butt join along the bisector through the node: shallow bend and unequal thickness.
    let w = e.t - f.t;
    if w.len() > tol.angle.max(MIN_SIN) {
        let b = all(Cap {
            p: node,
            d: V2 { x: -w.y, y: w.x },
        });
        if ok(&b) {
            return Ok((b, None));
        }
    }
    // Bevel: both walls are cut square through the meeting point of the inner faces;
    // the outer wedge between the ends is the filler.
    let ccw = e.t.cross(f.t) > 0.0;
    let (ei, eo, fi, fo) = if ccw {
        (e.smax, e.smin, f.smin, f.smax)
    } else {
        (e.smin, e.smax, f.smax, f.smin)
    };
    let i = intersect(node + e.n * ei, e.t, node + f.n * fi, f.t, tol.angle).ok_or(err)?;
    let (se, sf) = ((i - node).dot(e.t), (i - node).dot(f.t));
    let (le_len, lf_len) = (strips[e.strip].length(), strips[f.strip].length());
    if !(se > tol.length && sf > tol.length && se < le_len - tol.length && sf < lf_len - tol.length)
    {
        return Err(JoinError::Overlapping {
            a: e.strip.min(f.strip),
            b: e.strip.max(f.strip),
        });
    }
    let oe = node + e.t * se + e.n * eo;
    let of = node + f.t * sf + f.n * fo;
    let mut tri = vec![i, oe, of];
    if crate::profile::signed_area(&tri) < 0.0 {
        tri.reverse();
    }
    let caps = [
        vec![Some(Cap { p: i, d: e.n }); le.len()],
        vec![Some(Cap { p: i, d: f.n }); lf.len()],
    ];
    let fill = (crate::profile::signed_area(&tri) > tol.length * tol.length).then_some(tri);
    Ok((caps, fill))
}

/// Miter length limit relative to the sum of the corner wall thicknesses.
const MITER_LIMIT: f64 = 2.0;

/// The ends of `e` cross both faces of their layers at a distance from the node of at most `reach`
/// and before the far end of the wall.
fn caps_ok(
    strips: &[Strip],
    e: &End,
    node: V2,
    caps: &[Option<Cap>],
    reach: f64,
    tol: Tol,
) -> bool {
    let s = &strips[e.strip];
    let (b, len) = (s.bounds(), s.length());
    caps.iter().enumerate().all(|(h, c)| {
        let Some(c) = c else { return false };
        [b[h], b[h + 1]].iter().all(|&o| {
            let o = if e.at_b { -o } else { o };
            intersect(node + e.n * o, e.t, c.p, c.d, 1e-9).is_some_and(|p| {
                (p - node).dot(e.t) < len - tol.length && (p - node).len() <= reach
            })
        })
    })
}

/// A wall end abuts the body of another wall (T join). Each layer runs through
/// less important host layers up to the first equal or more important one; the host layers passed
/// through receive a cut along the side faces of the passing layers.
/// `cand` lists host candidates in ascending order; `over` overrides the geometry of one wall.
fn tee(
    strips: &[Strip],
    cand: &[usize],
    over: Option<(usize, &Strip)>,
    i: usize,
    node: V2,
    tol: Tol,
) -> Option<Tee> {
    let own = &strips[i];
    let away = if (own.b - node).len() > (own.a - node).len() {
        own.dir()
    } else {
        -own.dir()
    };
    for &j in cand {
        if j == i {
            continue;
        }
        let host = match over {
            Some((e, s)) if e == j => s,
            _ => &strips[j],
        };
        if stacked(own, host, tol) {
            continue;
        }
        let (d, n) = (host.dir(), host.normal());
        let rel = node - host.a;
        let along = rel.x * d.x + rel.y * d.y;
        let off = rel.x * n.x + rel.y * n.y;
        let bounds = host.bounds();
        let (lo, hi) = (bounds[0], *bounds.last().unwrap());
        let inside_len = along > tol.length && along < host.length() - tol.length;
        if inside_len && off >= lo - tol.length && off <= hi + tol.length {
            let side = away.x * n.x + away.y * n.y;
            if side.abs() <= tol.angle {
                continue; // parallel to the host: not a T
            }
            let l = host.layers.len();
            // Host layers from the near face inward.
            let order: Vec<usize> = if side > 0.0 {
                (0..l).rev().collect()
            } else {
                (0..l).collect()
            };
            let far = |h: usize| if side > 0.0 { bounds[h] } else { bounds[h + 1] };
            let near = if side > 0.0 { hi } else { lo };
            let depth: Vec<usize> = own
                .layers
                .iter()
                .map(|ol| {
                    order
                        .iter()
                        .take_while(|&&h| host.layers[h].priority > ol.priority)
                        .count()
                })
                .collect();
            let caps = depth
                .iter()
                .map(|&k| Cap {
                    p: host.a + n * if k == 0 { near } else { far(order[k - 1]) },
                    d,
                })
                .collect();
            let ob = own.bounds();
            let side_line = |o: f64| Cap {
                p: own.a + own.normal() * o,
                d: own.dir(),
            };
            let mut cuts = vec![];
            for (idx, &h) in order.iter().enumerate() {
                let mut k = 0;
                while k < depth.len() {
                    if depth[k] <= idx {
                        k += 1;
                        continue;
                    }
                    let k0 = k;
                    while k < depth.len() && depth[k] > idx {
                        k += 1;
                    }
                    cuts.push(Cut {
                        host: j,
                        layer: h,
                        cutter: i,
                        lines: [side_line(ob[k0]), side_line(ob[k])],
                    });
                }
            }
            return Some(Tee { caps, cuts });
        }
    }
    None
}

/// Plan of each wall layer: layer pieces (usually one, more with through cuts).
pub fn layer_footprints(
    s: &Strip,
    pieces: &[LayerPieces],
    strip: usize,
    tol: Tol,
) -> Result<Vec<Vec<Profile>>, JoinError> {
    let (d, n) = (s.dir(), s.normal());
    let at = |caps: &[Option<Cap>; 2], end: usize, o: f64| -> V2 {
        let base = if end == 0 { s.a } else { s.b } + n * o;
        match caps[end] {
            Some(c) => intersect(base, d, c.p, c.d, tol.angle).unwrap_or(base),
            None => base,
        }
    };
    let bounds = s.bounds();
    bounds
        .windows(2)
        .zip(pieces)
        .enumerate()
        .map(|(layer, (w, ps))| {
            ps.iter()
                .filter_map(|c| {
                    let mut ring = vec![
                        at(c, 0, w[0]),
                        at(c, 1, w[0]),
                        at(c, 1, w[1]),
                        at(c, 0, w[1]),
                    ];
                    // Length along each face; a cut at or past an end leaves no piece. A whole wall
                    // swallowed by its own ends stays an error.
                    let low = (ring[1] - ring[0]).dot(d);
                    let high = (ring[2] - ring[3]).dot(d);
                    if ps.len() > 1 && low <= tol.length && high <= tol.length {
                        return None;
                    }
                    // A cut through a mitred end leaves a triangle: its apex is where the caps meet.
                    if ps.len() > 1 && (low <= tol.length || high <= tol.length) {
                        let line = |end: usize| match c[end] {
                            Some(c) => (c.p, c.d),
                            None => (if end == 0 { s.a } else { s.b }, n),
                        };
                        let ((p0, d0), (p1, d1)) = (line(0), line(1));
                        if let Some(apex) = intersect(p0, d0, p1, d1, tol.angle) {
                            ring = if low <= tol.length {
                                vec![apex, ring[2], ring[3]]
                            } else {
                                vec![ring[0], ring[1], apex]
                            };
                        }
                    }
                    Some(Profile::new(ring, vec![], tol).map_err(|cause| JoinError::Degenerate {
                        strip,
                        layer,
                        cause,
                    }))
                })
                .collect()
        })
        .collect()
}

/// Volumes and areas per layer: exact, openings are subtracted analytically.
pub fn layer_quantities(
    s: &Strip,
    footprints: &[Vec<Profile>],
    openings: &[Opening],
    strip: usize,
) -> Result<Vec<LayerQty>, JoinError> {
    for (k, o) in openings.iter().enumerate() {
        if !opening_within(o, s.length(), s.height) {
            return Err(JoinError::OpeningOutside { strip, opening: k });
        }
    }
    let cut: f64 = openings.iter().map(|o| o.width * o.height).sum();
    Ok(footprints
        .iter()
        .zip(&s.layers)
        .map(|(f, l)| {
            let area: f64 = f.iter().map(Profile::area).sum();
            LayerQty {
                plan_area: area,
                volume: area * s.height - cut * l.thickness,
            }
        })
        .collect())
}

/// Layer solids (without opening cuts; those arrive with the K2 booleans).
pub fn layer_solids(s: &Strip, footprints: &[Vec<Profile>], tol: Tol) -> Vec<Vec<Solid>> {
    footprints
        .iter()
        .map(|ps| {
            ps.iter()
                .map(|f| Solid::extrude(f, s.height, tol).translated_z(s.base))
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::v2;

    #[test]
    fn split_openings_rebases_and_rejects_straddle() {
        let o = |along, width| Opening {
            along,
            width,
            sill: 0.0,
            height: 1.0,
        };
        let (l, r) = split_openings(&[o(1.0, 0.9), o(4.0, 1.2), o(3.0, 0.5)], 3.0).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].along, r[1].along), (1.0, 0.0));
        let e = split_openings(&[o(1.0, 0.9), o(2.5, 1.0)], 3.0).unwrap_err();
        assert_eq!(e, JoinError::OpeningStraddlesSplit { opening: 1 });
    }

    fn wall(a: V2, b: V2, layers: &[f64]) -> Strip {
        let total: f64 = layers.iter().sum();
        Strip {
            a,
            b,
            layers: layers.iter().map(|&t| Layer::new(t)).collect(),
            offset0: -total / 2.0,
            base: 0.0,
            height: 3.0,
        }
    }

    fn plan_area(strips: &[Strip]) -> f64 {
        let tol = Tol::default();
        let j = join(strips, tol).unwrap();
        let mut sum = 0.0;
        for (i, s) in strips.iter().enumerate() {
            for f in layer_footprints(s, &j.pieces[i], i, tol)
                .unwrap()
                .iter()
                .flatten()
            {
                assert!(f.area() > 0.0);
                sum += f.area();
            }
        }
        sum + j
            .fillers
            .iter()
            .map(|f| crate::profile::signed_area(f).abs())
            .sum::<f64>()
    }

    #[test]
    fn l_corner_tiles_without_gap_or_overlap() {
        let s = [
            wall(v2(0., 0.), v2(5., 0.), &[0.3]),
            wall(v2(5., 0.), v2(5., 4.), &[0.3]),
        ];
        assert!((plan_area(&s) - 2.7).abs() < 1e-12);
    }

    #[test]
    fn l_corner_of_different_thicknesses_and_reversed_wall() {
        // The second wall is drawn toward the node rather than away from it; the result is the same.
        let s = [
            wall(v2(0., 0.), v2(5., 0.), &[0.3]),
            wall(v2(5., 4.), v2(5., 0.), &[0.2]),
        ];
        // Union: [0,5.1]×[-0.15,0.15] + [4.9,5.1]×[0.15,4]
        assert!((plan_area(&s) - (5.1 * 0.3 + 0.2 * 3.85)).abs() < 1e-12);
    }

    #[test]
    fn layered_corner_keeps_layer_order_and_total() {
        let s = [
            wall(v2(0., 0.), v2(5., 0.), &[0.1, 0.15, 0.05]),
            wall(v2(5., 0.), v2(5., 4.), &[0.1, 0.15, 0.05]),
        ];
        assert!((plan_area(&s) - 2.7).abs() < 1e-12);
    }

    #[test]
    fn tee_trims_to_near_face_of_host() {
        let s = [
            wall(v2(0., 0.), v2(10., 0.), &[0.3]),
            wall(v2(5., 4.), v2(5., 0.), &[0.3]),
        ];
        let tol = Tol::default();
        let j = join(&s, tol).unwrap();
        let f = layer_footprints(&s[1], &j.pieces[1], 1, tol).unwrap();
        assert!((f[0][0].area() - 0.3 * 3.85).abs() < 1e-12);
        // an axis shortened along the body to the host face (import) gives the same abutment
        let s = [s[0].clone(), wall(v2(5., 4.), v2(5., 0.15), &[0.3])];
        let j = join(&s, tol).unwrap();
        let f = layer_footprints(&s[1], &j.pieces[1], 1, tol).unwrap();
        assert!((f[0][0].area() - 0.3 * 3.85).abs() < 1e-12);
    }

    #[test]
    fn three_way_node_gets_filler_and_valid_layers() {
        let s = [
            wall(v2(0., 0.), v2(5., 0.), &[0.3]),
            wall(v2(0., 0.), v2(-3., 3.), &[0.2]),
            wall(v2(0., 0.), v2(-3., -3.), &[0.25]),
        ];
        let tol = Tol::default();
        let j = join(&s, tol).unwrap();
        assert_eq!(j.fillers.len(), 1);
        for (i, w) in s.iter().enumerate() {
            assert!(layer_footprints(w, &j.pieces[i], i, tol).is_ok());
        }
    }

    #[test]
    fn straight_continuation_is_square_cut() {
        let s = [
            wall(v2(0., 0.), v2(5., 0.), &[0.3]),
            wall(v2(5., 0.), v2(9., 0.), &[0.3]),
        ];
        assert!((plan_area(&s) - 9.0 * 0.3).abs() < 1e-12);
    }

    /// Both walls past the corner, at any bend and with layers: outline by outline the corner of
    /// the same walls drawn exactly to it.
    #[test]
    fn a_corner_both_walls_run_past_is_solved_as_the_exact_one() {
        let tol = Tol::default();
        for (la, lb) in [(vec![0.2], vec![0.2]), (vec![0.38], vec![0.2]), (vec![0.02, 0.2, 0.02], vec![0.02, 0.1])] {
            for deg in [40.0_f64, 90.0, 135.0, -70.0] {
                let d = v2(deg.to_radians().cos(), deg.to_radians().sin());
                let rings = |p: f64, q: f64| {
                    let s = [wall(v2(-p, 0.), v2(5., 0.), &la), wall(d * -q, d * 5.0, &lb)];
                    let j = join(&s, tol).unwrap();
                    let of = |i: usize| layer_footprints(&s[i], &j.pieces[i], i, tol).unwrap();
                    [of(0), of(1)].into_iter().flatten().flatten().flat_map(|p| p.outer).collect::<Vec<V2>>()
                };
                let exact = rings(0.0, 0.0);
                for (p, q) in [(0.01, 0.01), (0.03, 0.05), (0.06, 0.02)] {
                    let got = rings(p, q);
                    assert_eq!(got.len(), exact.len());
                    let far = got.iter().zip(&exact).map(|(a, b)| (*a - *b).len()).fold(0.0, f64::max);
                    assert!(far < 1e-9, "{la:?} {lb:?} {deg}: past by {p} and {q}: {far}");
                }
            }
        }
    }

    /// Two walls that end inside a third one running through their crossing are T joins at it, not a
    /// corner inside it: the outlines are those of the exact drawing.
    #[test]
    fn walls_that_run_past_a_corner_inside_a_third_wall_stop_at_it() {
        let tol = Tol::default();
        let rings = |past: f64| {
            let d = v2(1.0, 1.0) * 0.5_f64.sqrt();
            let s = [
                wall(v2(-5., 0.), v2(5., 0.), &[0.2]),
                wall(v2(0., 4.), v2(0., -past), &[0.1]),
                wall(d * 5.0, d * -past, &[0.1]),
            ];
            let j = join(&s, tol).unwrap();
            let of = |i: usize| layer_footprints(&s[i], &j.pieces[i], i, tol).unwrap();
            (0..3).flat_map(of).flatten().flat_map(|p| p.outer).collect::<Vec<V2>>()
        };
        let (exact, got) = (rings(0.0), rings(0.04));
        assert_eq!(got.len(), exact.len());
        let far = got.iter().zip(&exact).map(|(a, b)| (*a - *b).len()).fold(0.0, f64::max);
        assert!(far < 1e-9, "{far}");
        assert!(got[4..].iter().all(|p| p.y > 0.1 - 1e-9), "{got:?}");
    }

    #[test]
    fn overlapping_walls_are_reported() {
        let s = [
            wall(v2(0., 0.), v2(5., 0.), &[0.3]),
            wall(v2(0., 0.), v2(3., 0.), &[0.3]),
        ];
        assert_eq!(
            join(&s, Tol::default()).unwrap_err(),
            JoinError::Overlapping { a: 0, b: 1 }
        );
    }

    #[test]
    fn openings_are_deducted_per_layer_exactly() {
        let w = wall(v2(0., 0.), v2(6., 0.), &[0.2, 0.1]);
        let tol = Tol::default();
        let f = layer_footprints(&w, &plain_pieces(&w), 0, tol).unwrap();
        let door = Opening {
            along: 1.0,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
        };
        let q = layer_quantities(&w, &f, &[door], 0).unwrap();
        assert!((q[0].volume - (6.0 * 0.2 * 3.0 - 0.9 * 2.1 * 0.2)).abs() < 1e-12);
        assert!((q[1].volume - (6.0 * 0.1 * 3.0 - 0.9 * 2.1 * 0.1)).abs() < 1e-12);
        let bad = Opening { along: 5.5, ..door };
        assert_eq!(
            layer_quantities(&w, &f, &[bad], 0).unwrap_err(),
            JoinError::OpeningOutside {
                strip: 0,
                opening: 0
            }
        );
    }

    #[test]
    fn layer_solids_are_valid_and_sit_on_base() {
        let mut w = wall(v2(0., 0.), v2(4., 0.), &[0.2]);
        w.base = 3.0;
        let tol = Tol::default();
        let f = layer_footprints(&w, &plain_pieces(&w), 0, tol).unwrap();
        let solids = layer_solids(&w, &f, tol);
        assert_eq!(solids[0][0].validate(0), Ok(()));
        assert!(solids[0][0].verts.iter().all(|v| v.z >= 3.0 && v.z <= 6.0));
        assert!((solids[0][0].volume() - 4.0 * 0.2 * 3.0).abs() < 1e-12);
    }

    #[test]
    fn x_crossing_area_equals_union() {
        let s = [
            wall(v2(0., 0.), v2(10., 0.), &[0.3]),
            wall(v2(5., -4.), v2(5., 4.), &[0.2]),
        ];
        let r = resolve_crossings(&s, Tol::default());
        assert_eq!(r.len(), 3);
        // 10*0.3 + 8*0.2 - 0.3*0.2
        assert!((plan_area(&r) - (3.0 + 1.6 - 0.06)).abs() < 1e-12);
    }

    #[test]
    fn split_preserves_area_and_volume() {
        let w = wall(v2(0., 0.), v2(6., 0.), &[0.2, 0.1]);
        let tol = Tol::default();
        let (p, q) = split_at(&w, 2.5, tol).unwrap();
        let vol = |s: &Strip| {
            let f = layer_footprints(s, &plain_pieces(s), 0, tol).unwrap();
            let a: f64 = f.iter().flatten().map(|x| x.area()).sum();
            (a, a * s.height)
        };
        let (a0, v0) = vol(&w);
        let (a1, v1) = vol(&p);
        let (a2, v2_) = vol(&q);
        assert!((a1 + a2 - a0).abs() < 1e-12 && (v1 + v2_ - v0).abs() < 1e-12);
        assert!((a0 - 1.8).abs() < 1e-12);
    }

    /// Finish / structural / finish with priorities 5 / 1 / 5.
    fn wall3(a: V2, b: V2, t: [f64; 3]) -> Strip {
        let mut w = wall(a, b, &t);
        for (l, p) in w.layers.iter_mut().zip([5, 1, 5]) {
            l.priority = p;
        }
        w
    }

    const T3: [f64; 3] = [0.02, 0.2, 0.02];

    #[test]
    fn tee_core_runs_through_host_finish() {
        let s = [
            wall3(v2(0., 0.), v2(10., 0.), T3),
            wall3(v2(5., 4.), v2(5., 0.), T3),
        ];
        let tol = Tol::default();
        let j = join(&s, tol).unwrap();
        let fa = layer_footprints(&s[1], &j.pieces[1], 1, tol).unwrap();
        // The structural layer reaches the structural host face y = 0.10, the finishes reach the host face y = 0.12.
        assert!((fa[1][0].area() - 0.2 * 3.9).abs() < 1e-12);
        assert!((fa[0][0].area() - 0.02 * 3.88).abs() < 1e-12);
        assert!((fa[2][0].area() - 0.02 * 3.88).abs() < 1e-12);
        let fh = layer_footprints(&s[0], &j.pieces[0], 0, tol).unwrap();
        assert_eq!(fh.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 2]);
        let top: f64 = fh[2].iter().map(Profile::area).sum();
        assert!((top - 0.02 * 9.8).abs() < 1e-12);
        assert!((plan_area(&s) - (10.0 * 0.24 + 0.24 * 3.88)).abs() < 1e-12);
    }

    #[test]
    fn tee_from_below_cuts_the_other_finish() {
        let s = [
            wall3(v2(0., 0.), v2(10., 0.), T3),
            wall3(v2(5., -4.), v2(5., 0.), T3),
        ];
        let j = join(&s, Tol::default()).unwrap();
        assert_eq!(
            j.pieces[0].iter().map(Vec::len).collect::<Vec<_>>(),
            [2, 1, 1]
        );
        assert!((plan_area(&s) - (10.0 * 0.24 + 0.24 * 3.88)).abs() < 1e-12);
    }

    #[test]
    fn x_crossing_with_priorities_equals_union() {
        let s = [
            wall3(v2(0., 0.), v2(10., 0.), T3),
            wall3(v2(5., -4.), v2(5., 4.), T3),
        ];
        let r = resolve_crossings(&s, Tol::default());
        assert!((plan_area(&r) - (10.0 * 0.24 + 8.0 * 0.24 - 0.24 * 0.24)).abs() < 1e-12);
    }

    #[test]
    fn l_corner_with_mixed_priorities_equals_union() {
        let union = 5.15 * 0.24 + 0.3 * 3.88;
        for dy in [4.0, -4.0] {
            let core = wall(v2(5., 0.), v2(5., dy), &[0.3]);
            let s = [wall3(v2(0., 0.), v2(5., 0.), T3), core.clone()];
            assert!((plan_area(&s) - union).abs() < 1e-12);
            // Reversed order and wall direction give the same union.
            let r = [
                Strip {
                    a: core.b,
                    b: core.a,
                    ..core
                },
                wall3(v2(5., 0.), v2(0., 0.), T3),
            ];
            assert!((plan_area(&r) - union).abs() < 1e-12);
        }
        let s = [
            wall3(v2(0., 0.), v2(5., 0.), T3),
            wall3(v2(5., 0.), v2(5., 4.), [0.01, 0.3, 0.03]),
        ];
        assert!((plan_area(&s) - (5.17 * 0.24 + 0.34 * 3.88)).abs() < 1e-12);
    }

    #[test]
    fn overlapping_cuts_are_reported() {
        let s = [
            wall3(v2(0., 0.), v2(10., 0.), T3),
            wall3(v2(5., 4.), v2(5., 0.), T3),
            wall3(v2(5.1, 4.), v2(5.1, 0.), T3),
        ];
        assert_eq!(
            join(&s, Tol::default()).unwrap_err(),
            JoinError::CutOverlap {
                strip: 0,
                layer: 2,
                a: 1,
                b: 2
            }
        );
    }

    #[test]
    fn split_at_ends_errors() {
        let w = wall(v2(0., 0.), v2(6., 0.), &[0.2]);
        let tol = Tol::default();
        for t in [0.0, 6.0, -1.0, 7.0] {
            assert_eq!(split_at(&w, t, tol).unwrap_err(), JoinError::SplitOutside);
        }
    }

    #[test]
    fn nearly_parallel_walls_with_zero_angle_tol_are_typed_error() {
        let tol = Tol {
            length: 1e-6,
            angle: 0.0,
        };
        for eps in [1e-13, 1e-15] {
            let s = [
                wall(v2(0., 0.), v2(5., 0.), &[0.3]),
                wall(v2(5., 0.), v2(10., eps), &[0.3]),
            ];
            assert_eq!(
                join(&s, tol).unwrap_err(),
                JoinError::NearlyParallel { a: 0, b: 1 }
            );
        }
        let three = [
            wall(v2(0., 0.), v2(5., 0.), &[0.3]),
            wall(v2(0., 0.), v2(-5., 1e-14), &[0.3]),
            wall(v2(0., 0.), v2(0., 4.), &[0.3]),
        ];
        assert!(matches!(
            join(&three, tol),
            Err(JoinError::NearlyParallel { .. }) | Ok(_)
        ));
    }

    #[test]
    fn split_at_tee_point_keeps_total_exactly() {
        let a = wall(v2(0., 0.), v2(10., 0.), &[0.1, 0.2]);
        let tol = Tol::default();
        let (l, r) = split_at(&a, 5.0, tol).unwrap();
        let s = [l, r, wall(v2(5., 0.), v2(5., 4.), &[0.3])];
        let j = join(&s, tol).unwrap();
        assert!(j.fillers.is_empty());
        let split = plan_area(&s);
        let unsplit_t = plan_area(&[a, wall(v2(5., 0.), v2(5., 4.), &[0.3])]);
        assert!((split - unsplit_t).abs() < 1e-12, "{split} vs {unsplit_t}");
    }

    #[test]
    fn genuine_three_way_filler_has_owner() {
        let s = [
            wall(v2(0., 0.), v2(5., 0.), &[0.3]),
            wall(v2(0., 0.), v2(-3., 3.), &[0.2]),
            wall(v2(0., 0.), v2(-3., -3.), &[0.25]),
        ];
        let j = join(&s, Tol::default()).unwrap();
        assert_eq!(j.filler_owners, vec![(0, 0)]);
    }

    #[test]
    fn giant_wall_does_not_slow_join_or_change_results() {
        let mut walls: Vec<Strip> = (0..10_000)
            .map(|k| {
                let (x, y) = ((k % 100) as f64 * 5.0, (k / 100) as f64 * 5.0);
                wall(v2(x, y), v2(x + 1.0, y), &[0.2])
            })
            .collect();
        // candidates are counted, not time, which a busy machine stretches
        let count = |walls: &[Strip]| {
            crate::grid::FOUND.with(|c| c.set(0));
            let j = join(walls, Tol::default()).unwrap();
            (j, crate::grid::FOUND.with(|c| c.get()))
        };
        let (base, n_base) = count(&walls);
        walls.push(wall(v2(0.0, -50.0), v2(1e9, -50.0), &[0.2]));
        let (with, n_with) = count(&walls);
        assert_eq!(
            format!("{:?}", base.pieces),
            format!("{:?}", &with.pieces[..10_000])
        );
        assert_eq!(base.fillers, with.fillers);
        eprintln!("GIANTWALL {n_base} candidates, {n_with} with the giant wall");
        // the giant wall itself may come up in every one of the two queries per wall end
        assert!(n_base >= 40_000 && n_with <= 2 * n_base + 4 * 20_002, "{n_with} vs {n_base}");
    }

    /// Corner of two walls at any bend: pieces neither overlap nor leave gaps at the node,
    /// vertices have no spikes, area is exact; otherwise only a typed wall-overlap error.
    #[test]
    fn corner_sweep_is_valid_at_every_bend() {
        use crate::predicates::point_in_ring;
        use std::f64::consts::PI;
        let tol = Tol::default();
        let cases: [(&[f64], &[f64], f64, f64); 5] = [
            (&[0.3], &[0.3], 5.0, 4.0),
            (&[0.3], &[0.2], 5.0, 4.0),
            (&[0.1, 0.15, 0.05], &[0.05, 0.1], 5.0, 1.0),
            (&[0.3], &[0.25], 5.0, 0.3),
            (&[0.3], &[0.3], 0.5, 0.5),
        ];
        let mut degs: Vec<f64> = vec![0.1, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 10.0];
        degs.extend((1..18).map(|k| k as f64 * 10.0));
        degs.extend([175.0, 178.0, 179.0, 179.5, 179.9]);
        let (mut ok, mut over) = (0, 0);
        for &(la, lb, len1, len2) in &cases {
            for &deg in &degs {
                for sg in [1.0, -1.0] {
                    let th = deg.to_radians() * sg;
                    let node = v2(len1, 0.);
                    let s = [
                        wall(v2(0., 0.), node, la),
                        wall(node, node + v2(th.cos(), th.sin()) * len2, lb),
                    ];
                    let j = match join(&s, tol) {
                        Ok(j) => j,
                        Err(JoinError::Overlapping { .. }) => {
                            // The inner faces meet beyond the end of one of the walls.
                            let phi = PI - deg.to_radians();
                            let (ha, hb) =
                                (la.iter().sum::<f64>() / 2.0, lb.iter().sum::<f64>() / 2.0);
                            let sa = (hb + ha * phi.cos()) / phi.sin();
                            let sb = (ha + hb * phi.cos()) / phi.sin();
                            assert!(
                                sa >= len1 - 1e-6 || sb >= len2 - 1e-6,
                                "{la:?} {lb:?} {deg}"
                            );
                            over += 1;
                            continue;
                        }
                        Err(e) => panic!("{la:?} {lb:?} {deg} {sg}: {e:?}"),
                    };
                    ok += 1;
                    let mut rings: Vec<Vec<V2>> = vec![];
                    let mut area = 0.0;
                    for (i, w) in s.iter().enumerate() {
                        let fp = layer_footprints(w, &j.pieces[i], i, tol)
                            .unwrap_or_else(|e| panic!("{la:?} {lb:?} {deg} {sg}: {e:?}"));
                        for p in fp.iter().flatten() {
                            assert!(p.area() > 0.0);
                            area += p.area();
                            rings.extend(p.rings().cloned());
                        }
                    }
                    for f in &j.fillers {
                        area += crate::profile::signed_area(f).abs();
                        rings.push(f.clone());
                    }
                    let (ta, tb): (f64, f64) = (la.iter().sum(), lb.iter().sum());
                    let reach = MITER_LIMIT * (ta + tb) + 1e-9;
                    // Wall rectangle from the far end to the node.
                    let inside = |w: &Strip, t: f64, p: V2| {
                        let (d, n) = (w.dir(), w.normal());
                        let r = p - w.a;
                        let (u, v) = (r.dot(d), r.dot(n));
                        u > -1e-9 && u < w.length() + 1e-9 && v.abs() < t / 2.0 + 1e-9
                    };
                    for r in &rings {
                        for &p in r {
                            assert!(
                                (p - node).len() <= reach
                                    || inside(&s[0], ta, p)
                                    || inside(&s[1], tb, p),
                                "spike {la:?} {lb:?} {deg} {sg}: {p:?}"
                            );
                        }
                    }
                    // Coverage: at most once everywhere, exactly once away from the node.
                    let m = 60;
                    let r = reach;
                    for a in 0..m {
                        for b in 0..m {
                            let p = node
                                + v2(
                                    -r + 2.0 * r * (a as f64 + 0.37) / m as f64,
                                    -r + 2.0 * r * (b as f64 + 0.61) / m as f64,
                                );
                            let cov = rings.iter().filter(|g| point_in_ring(p, g) > 0).count();
                            assert!(cov <= 1, "overlap {la:?} {lb:?} {deg} {sg} at {p:?}");
                        }
                    }
                    if la == lb && la.len() == 1 && j.fillers.is_empty() {
                        assert!(
                            (area - ta * (len1 + len2)).abs() < 1e-9,
                            "area {la:?} {deg} {sg}: {area}"
                        );
                    }
                }
            }
        }
        assert_eq!((ok, over), (248, 62));
    }

    /// Walls from the origin at the angles (degrees), one layer each.
    fn star(walls: &[(f64, f64)]) -> Vec<Strip> {
        let to = |deg: f64| v2(deg.to_radians().cos(), deg.to_radians().sin()) * 5.0;
        walls.iter().map(|&(deg, t)| wall(v2(0.0, 0.0), to(deg), &[t])).collect()
    }

    /// The outlines of the walls and fillers of a joint, and their area.
    fn joint_rings(s: &[Strip]) -> (Vec<Vec<V2>>, f64) {
        let tol = Tol::default();
        let j = join(s, tol).unwrap();
        let mut rings = j.fillers.clone();
        for (i, w) in s.iter().enumerate() {
            rings.extend(layer_footprints(w, &j.pieces[i], i, tol).unwrap().into_iter().flatten().map(|p| p.outer));
        }
        let area = rings.iter().map(|r| crate::profile::signed_area(r).abs()).sum();
        (rings, area)
    }

    /// No point of the wall strips near the origin is in two rings, and every one farther from it
    /// than `from` is in one.
    fn covered_once(s: &[Strip], rings: &[Vec<V2>], from: f64) {
        for (i, w) in s.iter().enumerate() {
            let t: f64 = w.layers.iter().map(|l| l.thickness).sum();
            let away = if w.a.len() < w.b.len() { w.dir() } else { -w.dir() };
            for k in 0..120 {
                for v in [-0.46, -0.31, -0.12, 0.07, 0.28, 0.46] {
                    let p = away * (0.003 + 0.01037 * k as f64) + w.normal() * (v * t);
                    let n = rings.iter().filter(|r| crate::predicates::point_in_ring(p, r) > 0).count();
                    assert!(n == 1 || (n == 0 && p.len() <= from), "{n} at {p:?} of wall {i}: {s:?}");
                }
            }
        }
    }

    /// Nearly in line, the higher wall would reach the far face of the lower one only a long way past
    /// the node: ends cut off before that left a hole.
    #[test]
    fn a_flat_corner_of_unequal_heights_has_no_hole() {
        for (low, high, deg, from) in
            [(0.06, 0.05, 176.0, 0.079), (0.06, 0.05, 184.0, 0.079), (0.2, 0.1, 176.0, 0.1), (0.05, 0.06, 179.0, 0.03)]
        {
            let mut s = star(&[(0.0, low), (deg, high)]);
            (s[0].height, s[1].height) = (2.0, 2.1);
            let (rings, area) = joint_rings(&s);
            covered_once(&s, &rings, from);
            // the joint line runs through the node
            assert!((area - 5.0 * (low + high)).abs() < 1e-9, "{low} {high} {deg}: {area}");
        }
        // at a square corner the higher wall still runs through
        let mut s = star(&[(0.0, 0.2), (90.0, 0.1)]);
        (s[0].height, s[1].height) = (2.0, 2.1);
        let j = join(&s, Tol::default()).unwrap();
        let high = &layer_footprints(&s[1], &j.pieces[1], 1, Tol::default()).unwrap()[0][0];
        assert!((high.area() - 5.1 * 0.1).abs() < 1e-9, "{}", high.area());
    }

    /// A thin wall over a much thicker one runs to its far face, however many of its own thicknesses
    /// that is; the lower wall ends at the near face.
    #[test]
    fn a_thin_higher_wall_runs_through_a_thick_one() {
        for (high, low) in [(0.05_f64, 0.5_f64), (0.08, 0.8)] {
            for deg in [60.0_f64, 90.0, 120.0] {
                for turned in 0..4 {
                    let mut s = star(&[(0.0, low), (deg, high)]);
                    (s[0].height, s[1].height) = (2.0, 2.5);
                    for (i, w) in s.iter_mut().enumerate() {
                        if turned >> i & 1 == 1 {
                            (w.a, w.b) = (w.b, w.a);
                        }
                    }
                    let slant = 2.0 * deg.to_radians().sin();
                    let j = join(&s, Tol::default()).unwrap();
                    let area = |i: usize| layer_footprints(&s[i], &j.pieces[i], i, Tol::default()).unwrap()[0][0].area();
                    assert!((area(1) - high * (5.0 + low / slant)).abs() < 1e-9, "{high} {deg}: {}", area(1));
                    assert!((area(0) - low * (5.0 - high / slant)).abs() < 1e-9, "{low} {deg}: {}", area(0));
                    // empty is only the corner of the lower wall behind the higher one
                    covered_once(&s, &joint_rings(&s).0, (low + high) / slant + 1e-3);
                }
            }
        }
    }

    /// Any two thicknesses, either wall higher, drawn either way round, one of them in layers. Only
    /// the wedge outside the crossing of the outer faces, or outside the limit of a mitre, is empty.
    #[test]
    fn flat_corners_of_unequal_heights_are_covered_once() {
        let all: [f64; 5] = [0.05, 0.08, 0.12, 0.3, 0.5];
        for (t1, t2) in all.iter().flat_map(|&a| all.map(|b| (a, b))) {
            for deg in [170.0, 174.0, 177.0, 179.0, 179.9, 180.1, 181.0, 183.0, 186.0, 190.0_f64] {
                let (sin, cos) = deg.to_radians().sin_cos();
                let crossing = (t1 * t1 + t2 * t2 + 2.0 * t1 * t2 * cos).max(0.0).sqrt() / 2.0 / sin.abs();
                let from = crossing.min(MITER_LIMIT * (t1 + t2)).max(t1.max(t2) / 2.0) + 1e-3;
                for case in 0..8 {
                    let mut s = star(&[(0.0, t1), (deg, t2)]);
                    s[case & 1].height = 2.5;
                    if case & 2 != 0 {
                        let w = &mut s[0];
                        w.layers = [0.3, 0.5, 0.2].map(|k| Layer::new(k * t1)).to_vec();
                        (w.a, w.b) = (w.b, w.a);
                    }
                    if case & 4 != 0 {
                        s.reverse();
                    }
                    covered_once(&s, &joint_rings(&s).0, from);
                }
            }
        }
    }

    /// Two of four walls nearly in line: their faces cross 0.86 m off the node, and one of the two
    /// was thinned down to there or the other ran on beside it.
    #[test]
    fn walls_nearly_in_line_at_a_node_of_four_keep_their_thickness() {
        for (first, last) in [(0.08, 0.05), (0.05, 0.08)] {
            for deg in [179.0, 181.0] {
                let s = star(&[(0.0, first), (60.0, 0.1), (120.0, 0.1), (deg, last)]);
                let (rings, _) = joint_rings(&s);
                covered_once(&s, &rings, 0.003);
                let filler = &join(&s, Tol::default()).unwrap().fillers[0];
                assert!(filler.iter().all(|p| p.len() < 0.2), "{first} {last} {deg}: {filler:?}");
            }
        }
    }

    /// Points of a grid of 2 cm round the origin that lie in two rings, or in none although in a wall.
    fn faults(s: &[Strip], rings: &[Vec<V2>]) -> usize {
        let at = |k: usize, shift: f64| -1.0 + 0.02 * (k as f64 + shift);
        let bad = |p: V2| {
            let n = rings.iter().filter(|r| crate::predicates::point_in_ring(p, r) > 0).count();
            let in_wall = s.iter().any(|w| {
                let (v, b) = (p.dot(w.normal()), w.bounds());
                p.dot(w.dir()) > 0.0 && v > b[0] + 1e-6 && v < b[b.len() - 1] - 1e-6
            });
            n > 1 || (n == 0 && in_wall)
        };
        (0..10_000).filter(|k| bad(v2(at(k % 100, 0.37), at(k / 100, 0.61)))).count()
    }

    /// 120 random nodes of 3 and 4 walls, two of them nearly in line, axes on or off the middle. In
    /// front of each stand the points it had wrong when the faces met at their far crossing or, where
    /// that turned an outline over, on the halving line at the outer face.
    #[test]
    fn nodes_of_walls_off_their_axis_are_no_worse_than_with_a_far_crossing() {
        let (mut clean, mut nodes) = (0, 0);
        for (i, line) in include_str!("../tests/data/off_centre_nodes.txt").lines().enumerate() {
            let (before, walls) = line.split_once("; ").unwrap();
            let before: usize = before.parse().unwrap();
            let mut s = vec![];
            for w in walls.split(", ") {
                let v: Vec<f64> = w.split(' ').map(|x| x.parse().unwrap()).collect();
                s.extend(star(&[(v[0], v[1])]));
                s.last_mut().unwrap().offset0 = v[2];
            }
            let rings = sound_outlines(&s);
            let now = faults(&s, &rings);
            assert!(now <= before + 2, "node {i}: {now} points wrong, {before} before");
            // the nodes a meeting always at the outer face made worse
            if [1, 3, 37, 40, 48, 76, 93].contains(&i) {
                assert_eq!(now, 0, "node {i}");
            }
            clean += usize::from(now <= 2);
            nodes += 1;
        }
        assert_eq!(nodes, 120);
        assert!(clean >= 84, "{clean}");
    }

    /// Every outline of a node round the origin runs counterclockwise or, for a wall, before its far
    /// end, and does not cross itself.
    fn sound_outlines(s: &[Strip]) -> Vec<Vec<V2>> {
        let j = join(s, Tol::default()).unwrap();
        for k in 0..s.len() {
            let end = end_frame(s, k, false);
            assert!(caps_ok(s, &end, v2(0.0, 0.0), &j.pieces[k][0][0][..1], f64::INFINITY, Tol::default()), "wall {k}: {s:?}");
        }
        let (rings, _) = joint_rings(s);
        assert!(rings.len() >= s.len(), "{s:?}");
        for r in &rings {
            assert!(!crossed(r) && crate::profile::signed_area(r) > 0.0, "{r:?} of {s:?}");
        }
        rings
    }

    /// 40 and 10 cm: the corner of the thick walls stays whole, 2 x 5.0 x 0.4 by their axes, and the
    /// thin one stops at its face, 0.2 m from the node.
    #[test]
    fn a_thin_wall_on_an_outside_corner_leaves_the_corner_whole() {
        for (thick, thin) in [(0.4, 0.1), (0.2, 0.1)] {
            let hand = 2.0 * 5.0 * thick + (5.0 - thick / 2.0) * thin;
            for case in 0..8 {
                let mut s = star(&[(0.0, thick), (90.0, thick), (180.0, thin)]);
                for (_, w) in s.iter_mut().enumerate().filter(|(i, _)| case & (1 << i) != 0) {
                    (w.a, w.b) = (w.b, w.a);
                }
                let (rings, area) = joint_rings(&s);
                assert!((area - hand).abs() < 1e-9, "{thick} {thin} {case}: {area}, by hand {hand}");
                // the outside corner, on the side of the thin wall
                let p = v2(-0.45 * thick, -0.4 * thick);
                assert_eq!(rings.iter().filter(|r| crate::predicates::point_in_ring(p, r) > 0).count(), 1, "{case}");
            }
        }
    }

    /// 5 cm at 31 degrees to one of two walls of 40 cm: its axis meets the face of that one at
    /// 0.2 / sin 31 from the node.
    #[test]
    fn a_thin_wall_beside_two_thick_ones_leaves_no_notch() {
        let s = star(&[(325.0, 0.4), (168.0, 0.05), (199.0, 0.4)]);
        let (rings, area) = joint_rings(&s);
        let hand = 2.0 * 5.0 * 0.4 + (5.0 - 0.2 / 31f64.to_radians().sin()) * 0.05;
        assert!((area - hand).abs() < 1e-9, "{area}, by hand {hand}");
        assert_eq!(faults(&s, &rings), 0);
    }

    /// The thin wall is higher than the thick ones: over them it still runs to the node.
    #[test]
    fn a_higher_thin_wall_does_not_stop_at_a_lower_corner() {
        let mut s = star(&[(0.0, 0.4), (90.0, 0.4), (180.0, 0.1)]);
        s[2].height += 1.0;
        assert_eq!(join(&s, Tol::default()).unwrap().fillers.len(), 1);
    }

    /// The meeting of the two walls nearly in line lies on the line of its neighbours, beyond one of them.
    #[test]
    fn a_filler_does_not_run_out_and_back_on_one_line() {
        let nodes = [
            [(0.0, 0.05), (42.0, 0.17), (115.0, 0.05), (181.0, 0.2)],
            [(0.0, 0.42), (46.0, 0.15), (98.0, 0.2), (170.0, 0.05)],
        ];
        for walls in nodes {
            let j = join(&star(&walls), Tol::default()).unwrap();
            let r = &j.fillers[0];
            assert_eq!(r.len(), 3, "{r:?}");
            assert!(crate::profile::signed_area(r) > 1e-3, "{r:?}");
            for i in 0..3 {
                let (d, e) = (r[(i + 1) % 3] - r[i], r[(i + 2) % 3] - r[(i + 1) % 3]);
                assert!(d.cross(e) > 1e-3 * d.len() * e.len(), "{r:?}");
            }
        }
    }

    /// Two thin walls between two thick ones: they met behind the line of a thick one, and the
    /// filler crossed itself or ran the other way round.
    #[test]
    fn thin_walls_between_thick_ones_leave_a_sound_filler() {
        let nodes = [
            [(0.0, 0.14), (44.0, 0.05), (120.0, 0.05), (188.0, 0.2)],
            [(0.0, 0.38), (79.0, 0.1), (144.0, 0.05), (189.0, 0.12)],
            [(0.0, 0.1), (55.0, 0.1), (141.0, 0.08), (189.0, 0.32)],
            [(0.0, 0.09), (83.0, 0.09), (125.0, 0.07), (195.0, 0.49)],
        ];
        for (walls, most) in nodes.iter().zip([4, 2, 13, 11]) {
            let s = star(walls);
            let now = faults(&s, &sound_outlines(&s));
            assert!(now <= most, "{now} points wrong: {walls:?}");
        }
    }

    /// Nearly in line, a wall of one layer over a lower one of three: turned layer by layer, the
    /// higher wall lost an eighth of the volume the two have by their axes.
    #[test]
    fn a_flat_corner_of_one_layer_and_three_keeps_the_volume() {
        for (deg, one, three, height) in
            [(174.0, 0.22, [0.09, 0.15, 0.21], 4.3), (170.0, 0.22, [0.11, 0.06, 0.2], 4.5), (175.0, 0.19, [0.2, 0.08, 0.06], 4.2)]
        {
            for swap in [false, true] {
                let mut s = star(&[(0.0, one), (deg, three.iter().sum())]);
                s[1].layers = three.map(Layer::new).to_vec();
                s[0].height = height;
                s[1].height = 2.0;
                let hand: f64 = s.iter().map(|w| 5.0 * w.layers.iter().map(|l| l.thickness).sum::<f64>() * w.height).sum();
                if swap {
                    s.reverse();
                }
                let j = join(&s, Tol::default()).unwrap();
                let volume: f64 = (0..2)
                    .map(|i| {
                        let prints = layer_footprints(&s[i], &j.pieces[i], i, Tol::default()).unwrap();
                        prints.iter().flatten().map(|p| p.area() * s[i].height).sum::<f64>()
                    })
                    .sum();
                assert!((volume - hand).abs() < 1e-6, "{deg} {swap}: {volume}, by hand {hand}");
            }
        }
    }

    /// Two walls of several layers, one higher: it runs to the far face of the lower one, however
    /// thin it is, or, where that is too far off, both end at one mitre through the node.
    #[test]
    fn a_higher_wall_of_layers_has_no_hole_over_a_lower_one() {
        for (deg, high, low, runs) in [
            (166.0_f64, [0.01, 0.04], [0.01, 0.04], false),
            (174.0, [0.2, 0.05], [0.05, 0.24], false),
            (144.0, [0.02, 0.08], [0.1, 0.4], true),
            (90.0, [0.01, 0.04], [0.1, 0.4], true),
        ] {
            let (t, u): (f64, f64) = (high.iter().sum(), low.iter().sum());
            for case in 0..4 {
                let mut s = star(&[(0.0, t), (deg, u)]);
                (s[0].layers, s[1].layers) = (high.map(Layer::new).to_vec(), low.map(Layer::new).to_vec());
                (s[0].height, s[1].height) = (3.9, 2.0);
                if case & 1 != 0 {
                    let w = &mut s[0];
                    (w.a, w.b) = (w.b, w.a);
                }
                let mut i = 0;
                if case & 2 != 0 {
                    s.reverse();
                    i = 1;
                }
                // as the model asks: `join` alone never runs a layered wall over another
                let j = join_with(&s, &[[None; 2]; 2], Tol::default()).unwrap();
                let area = |k: usize| -> f64 {
                    let prints = layer_footprints(&s[k], &j.pieces[k], k, Tol::default()).unwrap();
                    prints.iter().flatten().map(|p| p.area()).sum()
                };
                let past = if runs { u / 2.0 / deg.to_radians().sin() } else { 0.0 };
                assert!((area(i) - t * (5.0 + past)).abs() < 1e-9, "{deg} {case}: {}", area(i));
                if !runs {
                    assert!((area(1 - i) - 5.0 * u).abs() < 1e-9, "{deg} {case}: {}", area(1 - i));
                    let (sin, cos) = deg.to_radians().sin_cos();
                    let from = (t * t + u * u + 2.0 * t * u * cos).sqrt() / 2.0 / sin;
                    covered_once(&s, &joint_rings(&s).0, from + 1e-3);
                }
            }
        }
    }

    fn corner(deg: f64) -> Vec<Strip> {
        let a = deg.to_radians();
        let mk = |a: V2, b: V2| Strip {
            a,
            b,
            layers: vec![Layer::new(0.1), Layer::new(0.2)],
            offset0: -0.15,
            base: 0.0,
            height: 3.0,
        };
        let o = crate::math::v2(0.0, 0.0);
        vec![
            mk(crate::math::v2(5.0, 0.0), o),
            mk(o, crate::math::v2(5.0 * a.cos(), 5.0 * a.sin())),
        ]
    }

    /// Footprint area and the largest vertex distance from node (0, 0), among vertices closer than 3 m.
    fn prefs_area(strips: &[Strip], prefs: &[JoinPrefs]) -> (f64, f64) {
        let tol = Tol::default();
        let j = join_with(strips, prefs, tol).unwrap();
        let mut sum = 0.0;
        let mut reach: f64 = 0.0;
        for (i, s) in strips.iter().enumerate() {
            for l in layer_footprints(s, &j.pieces[i], i, tol).unwrap() {
                for p in l {
                    sum += crate::profile::signed_area(&p.outer).abs();
                    for q in &p.outer {
                        if q.len() < 3.0 {
                            reach = reach.max(q.len());
                        }
                    }
                }
            }
        }
        (sum, reach)
    }

    #[test]
    fn join_kinds_change_footprint() {
        use crate::wall_edit::{EndPrefs, JoinKind};
        let s = corner(90.0);
        let (base, corner_reach) = prefs_area(&s, &[]);
        let p = |kind, allowed| Some(EndPrefs { kind, allowed });
        let butt = prefs_area(&s, &[[None, p(JoinKind::Butt, true)], [None, None]]).0;
        let free = prefs_area(
            &s,
            &[
                [None, p(JoinKind::Butt, false)],
                [p(JoinKind::Butt, false), None],
            ],
        );
        // butt: same corner area with no double counting; without a join the ends stop at the node
        // (no outer corner vertex)
        assert!((butt - base).abs() < 1e-9, "{butt} {base}");
        assert!(free.1 < corner_reach - 1e-6, "{:?} {corner_reach}", free);
        let sq = prefs_area(&s, &[[None, p(JoinKind::SquareOff, true)], [None, None]]).0;
        assert!(sq.is_finite() && sq > 0.0);
    }

    #[test]
    fn acute_corner_reach_is_clamped() {
        use crate::wall_edit::{EndPrefs, JoinKind};
        for deg in [10.0, 170.0] {
            let s = corner(deg);
            let (area, _) = prefs_area(&s, &[]);
            assert!(area.is_finite() && area > 0.0, "{deg}");
            for kind in [JoinKind::Butt, JoinKind::SquareOff] {
                let p = [
                    [
                        None,
                        Some(EndPrefs {
                            kind,
                            allowed: true,
                        }),
                    ],
                    [None, None],
                ];
                let (area, reach) = prefs_area(&s, &p);
                assert!(area.is_finite() && area > 0.0, "{deg} {kind:?}");
                // the end is no farther than REACH_K·t along the wall (+ half a thickness across)
                assert!(
                    reach <= REACH_K * 0.3 + 0.3,
                    "{deg} {kind:?}: reach {reach}"
                );
            }
        }
    }
}
