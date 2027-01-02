// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Coordination of several models: clash tests between sets of elements from any source (the
//! project itself or a linked model), saved with their rules and rerun after a revision. A clash is
//! named by the two elements (source and the element's own id), so it keeps its status while the
//! geometry changes. Sources are only read. The two tables appear on first use; every write is one
//! journal entry, so it undoes like any edit.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};

use ddc_geom::math::v3;
use ddc_geom::mep::clash::{Aabb, Bvh};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::links::{clash_deep, Body};
use crate::ops::{log, Inv, Meta};
use crate::{ClipPlane, Error, Model, Orbit, Topic, TopicElem, Viewpoint};

type P3 = [f64; 3];

/// The source key of the project's own elements.
pub const HOST: &str = "";
/// Surfaces nearer than this only touch, m.
const CONTACT: f64 = 0.001;
/// Candidate pairs between two looks at `progress`.
const LOOK: usize = 64;

/// One element of one source, in project coordinates.
#[derive(Clone, Debug, Default)]
pub struct CoordElem {
    /// [`HOST`] or the name of the linked model.
    pub source: String,
    /// The element's id in its source file (its GlobalId), else `kind#number`.
    pub id: String,
    pub kind: String,
    pub level: String,
    /// Building service system, empty for anything else.
    pub system: String,
    /// Type and number as shown to a person; no part of the identity.
    pub name: String,
    pub body: Body,
}

/// One side of a test. An empty list takes everything.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoordSet {
    pub sources: Vec<String>,
    pub kinds: Vec<String>,
}

impl CoordSet {
    fn takes(&self, e: &CoordElem) -> bool {
        (self.sources.is_empty() || self.sources.contains(&e.source))
            && (self.kinds.is_empty() || self.kinds.contains(&e.kind))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoordRules {
    /// An overlap no deeper than this is not a clash, m.
    pub tolerance: f64,
    /// Required gap, m; 0 checks intersections only.
    pub clearance: f64,
    /// Also check two elements of one source against each other.
    pub within_source: bool,
    /// Pairs of kinds that are never reported.
    pub ignore_kinds: Vec<(String, String)>,
    /// Intersections whose overlap box has a side shorter than this are ignored, m.
    pub ignore_under: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoordTest {
    pub name: String,
    pub a: CoordSet,
    pub b: CoordSet,
    pub rules: CoordRules,
}

impl CoordTest {
    /// Changes with the sets and the rules, not with their order or the test's name.
    pub fn rule_hash(&self) -> String {
        let mut t = CoordTest { name: String::new(), ..self.clone() };
        for v in [&mut t.a.sources, &mut t.a.kinds, &mut t.b.sources, &mut t.b.kinds] {
            v.sort();
        }
        t.rules.ignore_kinds.sort();
        format!("{:016x}", crate::fnv1a(serde_json::to_string(&t).unwrap_or_default().as_bytes()))
    }
}

/// The source key of a linked model: its row in the project, so a new name or place in the list
/// keeps it, and a row number used again for another file does not.
pub fn coord_link_key(link: &crate::links::Link) -> String {
    format!("link-{}-{:x}", link.id, crate::fnv1a(link.path.as_bytes()))
}

/// A linked model got another source key: its colour, the test sets that name it and its stored
/// clashes follow. Returns `inv` with what puts them back.
pub(crate) fn move_source(db: &rusqlite::Connection, old: &str, new: &str, mut inv: Inv) -> Result<Inv, Error> {
    let there: Option<i64> = db
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='coord_source'", [], |r| r.get(0))
        .optional()?;
    if there.is_none() {
        return Ok(inv);
    }
    let text = |s: &str| rusqlite::types::Value::Text(s.to_string());
    let data_of = |key: &str| {
        let sql = "SELECT data FROM coord_source WHERE key=?1";
        db.query_row(sql, [key], |r| r.get::<_, String>(0)).optional()
    };
    if data_of(old)?.is_some() {
        // a row of the new key is left from a removed link that had this number
        let stale = data_of(new)?;
        db.execute("DELETE FROM coord_source WHERE key=?1", [new])?;
        let sql = "UPDATE coord_source SET key=?2 WHERE key=?1";
        db.execute(sql, params![old, new])?;
        inv = inv.sql(sql, vec![text(new), text(old)]);
        if let Some(data) = stale {
            inv = inv.sql("INSERT INTO coord_source(key, data) VALUES (?1, ?2)", vec![text(new), text(&data)]);
        }
    }
    let tests = db
        .prepare("SELECT name, def FROM coord_test")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    // the rule hash of a changed test, as it was and as it is
    let mut hashes = HashMap::new();
    for (name, def) in tests {
        let mut t: CoordTest = serde_json::from_str(&def)?;
        let was = t.rule_hash();
        let mut hit = false;
        for s in t.a.sources.iter_mut().chain(&mut t.b.sources).filter(|s| *s == old) {
            *s = new.to_string();
            hit = true;
        }
        if hit {
            let sql = "UPDATE coord_test SET def=?2 WHERE name=?1";
            db.execute(sql, params![name, serde_json::to_string(&t)?])?;
            inv = inv.sql(sql, vec![text(&name), text(&def)]);
            hashes.insert(name, (was, t.rule_hash()));
        }
    }
    let rows = db
        .prepare("SELECT test, ka, kb, data FROM coord_clash")?
        .query_map([], |r| Ok([r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut moved = vec![];
    for [test, ka, kb, data] in rows {
        let mut c: CoordClash = serde_json::from_str(&data)?;
        let named = c.a.source == old || c.b.source == old;
        // a clash seen by the test as it was stays seen by it
        let seen = hashes.get(&test).filter(|h| h.0 == c.rule);
        if !named && seen.is_none() {
            continue;
        }
        if let Some(h) = seen {
            c.rule = h.1.clone();
        }
        for r in [&mut c.a, &mut c.b] {
            if r.source == old {
                r.source = new.to_string();
            }
        }
        // a pair is stored with the lower key first, which the new key may change
        if c.a.key() > c.b.key() {
            std::mem::swap(&mut c.a, &mut c.b);
        }
        moved.push(([test, ka, kb], data, c));
    }
    // rows a removed link left under the new keys give way
    let mut left = vec![];
    for ([test, ka, kb], _, c) in &moved {
        let (na, nb) = (c.a.key(), c.b.key());
        if (&na, &nb) == (ka, kb) {
            continue;
        }
        let at = params![test, na, nb];
        let sql = "SELECT data FROM coord_clash WHERE test=?1 AND ka=?2 AND kb=?3";
        if let Some(data) = db.query_row(sql, at, |r| r.get::<_, String>(0)).optional()? {
            db.execute("DELETE FROM coord_clash WHERE test=?1 AND ka=?2 AND kb=?3", at)?;
            left.push([test.clone(), na, nb, data]);
        }
    }
    let sql = "UPDATE coord_clash SET ka=?4, kb=?5, data=?6 WHERE test=?1 AND ka=?2 AND kb=?3";
    for ([test, ka, kb], data, c) in moved {
        if left.iter().any(|l| l[0] == test && l[1] == ka && l[2] == kb) {
            continue;
        }
        let (na, nb) = (c.a.key(), c.b.key());
        db.execute(sql, params![test, ka, kb, na, nb, serde_json::to_string(&c)?])?;
        inv = inv.sql(sql, [&test, &na, &nb, &ka, &kb, &data].map(|s| text(s)).to_vec());
    }
    // undone after the rows above are back under their old keys
    for row in left {
        inv = inv.sql("INSERT INTO coord_clash(test, ka, kb, data) VALUES (?1, ?2, ?3, ?4)", row.map(|s| text(&s)).to_vec());
    }
    Ok(inv)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoordRef {
    pub source: String,
    pub id: String,
    pub kind: String,
    pub level: String,
    pub system: String,
    pub name: String,
}

impl CoordRef {
    fn of(e: &CoordElem) -> Self {
        CoordRef {
            source: e.source.clone(),
            id: e.id.clone(),
            kind: e.kind.clone(),
            level: e.level.clone(),
            system: e.system.clone(),
            name: e.name.clone(),
        }
    }

    /// Identity of the element across runs and revisions.
    pub fn key(&self) -> String {
        format!("{}/{}", self.source, self.id)
    }
}

/// A pair found by a run; `a` has the lower key.
#[derive(Clone, Debug, PartialEq)]
pub struct CoordHit {
    pub a: CoordRef,
    pub b: CoordRef,
    /// Box of the overlap, or of the two nearest points for a clearance.
    pub lo: P3,
    pub hi: P3,
    /// 0 for an intersection, else the free distance, m.
    pub gap: f64,
    /// An intersection, as against a clearance not kept (which may be 0: touching).
    pub overlap: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoordStatus {
    /// First seen in the last run.
    #[default]
    New,
    /// Seen before and still there (or back again).
    Open,
    Fixed,
    Accepted,
    /// Not found, but by other rules than it was: nothing says it is solved.
    Check,
}

impl CoordStatus {
    pub fn name(self) -> &'static str {
        match self {
            CoordStatus::New => "new",
            CoordStatus::Open => "open",
            CoordStatus::Fixed => "fixed",
            CoordStatus::Accepted => "accepted",
            CoordStatus::Check => "check",
        }
    }
}

/// One entry of a clash's history.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoordNote {
    /// Unix seconds.
    pub at: i64,
    /// Empty for what a run did.
    pub who: String,
    /// A status name, "assigned" or "comment".
    pub what: String,
    pub text: String,
}

/// Entries a clash keeps; the oldest go first.
pub const COORD_HISTORY: usize = 100;

/// What the coordinator calls one model and draws it with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoordSource {
    pub discipline: String,
    /// 0xRRGGBB; none leaves the model in its own grey.
    pub color: Option<u32>,
}

impl CoordClash {
    fn note(&mut self, who: &str, what: &str, text: &str, at: i64) {
        self.history.push(CoordNote { at, who: who.to_string(), what: what.to_string(), text: text.to_string() });
        let over = self.history.len().saturating_sub(COORD_HISTORY);
        self.history.drain(..over);
    }
}

/// The word a history entry and a tool answer use for a status.
pub fn coord_status_name(s: CoordStatus) -> &'static str {
    match s {
        CoordStatus::New => "new",
        CoordStatus::Open => "open",
        CoordStatus::Fixed => "fixed",
        CoordStatus::Accepted => "accepted",
        CoordStatus::Check => "check",
    }
}

/// A stored clash.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoordClash {
    pub a: CoordRef,
    pub b: CoordRef,
    pub status: CoordStatus,
    /// Who accepted it and why.
    pub by: String,
    pub why: String,
    pub lo: P3,
    pub hi: P3,
    pub gap: f64,
    /// [`CoordHit::overlap`] of the run that saw it last; rows without it go by the gap.
    pub overlap: Option<bool>,
    /// [`CoordTest::rule_hash`] of the run that saw it last.
    pub rule: String,
    /// Set when an accepted clearance became an overlap: the gap that had been accepted, m.
    pub was_gap: Option<f64>,
    pub first_run: i64,
    pub last_run: i64,
    /// The person who is to solve it.
    pub assignee: String,
    pub history: Vec<CoordNote>,
}

impl CoordClash {
    pub fn live(&self) -> bool {
        matches!(self.status, CoordStatus::New | CoordStatus::Open | CoordStatus::Check)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoordRun {
    pub run: i64,
    pub new: usize,
    pub open: usize,
    pub fixed: usize,
    pub accepted: usize,
    /// Not found by changed rules, so to check again.
    pub check: usize,
    /// Stored clashes left as they were because a source of theirs was not loaded.
    pub unchecked: usize,
}

// ---- geometry ----

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn along(a: P3, d: P3, t: f64) -> P3 {
    [a[0] + d[0] * t, a[1] + d[1] * t, a[2] + d[2] * t]
}

fn bounds(b: &Body) -> Option<(P3, P3)> {
    let mut it = b.tri.iter().flatten().filter_map(|&i| b.pos.get(i as usize));
    let first = *it.next()?;
    Some(it.fold((first, first), |(lo, hi), p| {
        (
            std::array::from_fn(|k| lo[k].min(p[k])),
            std::array::from_fn(|k| hi[k].max(p[k])),
        )
    }))
}

/// Nearest points of two segments.
fn seg_seg(p1: P3, q1: P3, p2: P3, q2: P3) -> (P3, P3) {
    let (d1, d2, r) = (sub(q1, p1), sub(q2, p2), sub(p1, p2));
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let (mut s, t);
    if a <= 1e-18 && e <= 1e-18 {
        return (p1, p2);
    }
    if a <= 1e-18 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = dot(d1, r);
        if e <= 1e-18 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = dot(d1, d2);
            let den = a * e - b * b;
            s = if den > 1e-12 * a * e { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let raw = (b * s + f) / e;
            t = raw.clamp(0.0, 1.0);
            if raw != t {
                s = ((b * t - c) / a).clamp(0.0, 1.0);
            }
        }
    }
    (along(p1, d1, s), along(p2, d2, t))
}

/// The foot of `p` on the triangle's plane, when it falls inside the triangle.
fn foot(p: P3, t: &[P3; 3]) -> Option<P3> {
    let (e1, e2, w) = (sub(t[1], t[0]), sub(t[2], t[0]), sub(p, t[0]));
    let (a, b, c) = (dot(e1, e1), dot(e1, e2), dot(e2, e2));
    let (d, e) = (dot(w, e1), dot(w, e2));
    let den = a * c - b * b;
    if den <= 1e-18 {
        return None;
    }
    let (u, v) = ((c * d - b * e) / den, (a * e - b * d) / den);
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| along(along(t[0], e1, u), e2, v))
}

/// The nearest points of two meshes that do not cross, if nearer than `within`.
fn nearest(a: &Body, b: &Body, within: f64, stop: &dyn Fn() -> bool) -> Option<(f64, P3, P3)> {
    let close = |body: &Body, other: (P3, P3)| -> Vec<[P3; 3]> {
        body.tris()
            .filter(|t| {
                (0..3).all(|k| {
                    let lo = t[0][k].min(t[1][k]).min(t[2][k]);
                    let hi = t[0][k].max(t[1][k]).max(t[2][k]);
                    lo <= other.1[k] + within && hi >= other.0[k] - within
                })
            })
            .collect()
    };
    let (ta, tb) = (close(a, bounds(b)?), close(b, bounds(a)?));
    let best: Cell<Option<(f64, P3, P3)>> = Cell::new(None);
    let keep = |p: P3, q: P3| {
        let d = dot(sub(p, q), sub(p, q)).sqrt();
        if d < within && best.get().is_none_or(|x| d < x.0) {
            best.set(Some((d, p, q)));
        }
    };
    let boxed = |t: &[P3; 3]| -> (P3, P3) {
        (
            std::array::from_fn(|k| t[0][k].min(t[1][k]).min(t[2][k])),
            std::array::from_fn(|k| t[0][k].max(t[1][k]).max(t[2][k])),
        )
    };
    let tb: Vec<([P3; 3], (P3, P3))> = tb.into_iter().map(|t| (t, boxed(&t))).collect();
    for x in &ta {
        if stop() {
            return None;
        }
        let bx = boxed(x);
        for (y, by) in &tb {
            // farther apart than the best so far: no nearer pair inside
            let limit = best.get().map_or(within, |b| b.0);
            if (0..3).any(|k| bx.0[k] - by.1[k] > limit || by.0[k] - bx.1[k] > limit) {
                continue;
            }
            for i in 0..3 {
                for j in 0..3 {
                    let (p, q) = seg_seg(x[i], x[(i + 1) % 3], y[j], y[(j + 1) % 3]);
                    keep(p, q);
                }
                if let Some(q) = foot(x[i], y) {
                    keep(x[i], q);
                }
                if let Some(p) = foot(y[i], x) {
                    keep(p, y[i]);
                }
            }
        }
    }
    best.get()
}

/// Area, normal and shortest side of the largest triangle of `b`.
fn largest_face(b: &Body) -> Option<(f64, P3, P3)> {
    let mut best: Option<(f64, P3, P3)> = None;
    for [p, q, r] in b.tris() {
        let e = [sub(q, p), sub(r, q), sub(p, r)];
        let n = cross(e[0], e[1]);
        let area = dot(n, n).sqrt();
        if area > best.map_or(0.0, |x| x.0) {
            let side = e.into_iter().min_by(|a, b| dot(*a, *a).total_cmp(&dot(*b, *b))).unwrap_or(e[0]);
            best = Some((area, n, side));
        }
    }
    best
}

/// Whether `a` enters the flat body `plate` by one face and leaves by the opposite one with its
/// whole cross-section, in the plate's own axes. `None` when `plate` is not a flat slab.
fn goes_through(a: &Body, plate: &Body) -> Option<bool> {
    let (_, n, side) = largest_face(plate)?;
    let unit = |v: P3| {
        let l = dot(v, v).sqrt();
        (l > 0.0).then(|| v.map(|c| c / l))
    };
    let (n, u) = (unit(n)?, unit(side)?);
    let axes = [n, u, cross(n, u)];
    let local = |p: P3| axes.map(|x| dot(p, x));
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in plate.tris().flatten().map(local) {
        for k in 0..3 {
            (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
        }
    }
    if plate.tris().flatten().map(local).any(|p| p[0] - lo[0] > CONTACT && hi[0] - p[0] > CONTACT) {
        return None;
    }
    let inside = |p: P3| (1..3).all(|k| p[k] >= lo[k] - CONTACT && p[k] <= hi[k] + CONTACT);
    let (mut before, mut after) = (false, false);
    for t in a.tris() {
        let t = t.map(local);
        for (p, q) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            before |= p[0] < lo[0] - CONTACT;
            after |= p[0] > hi[0] + CONTACT;
            // the part of the edge between the two faces
            if (lo[0]..=hi[0]).contains(&p[0]) && !inside(p) {
                return Some(false);
            }
            for face in [lo[0], hi[0]] {
                if (p[0] - face) * (q[0] - face) < 0.0 {
                    let f = (face - p[0]) / (q[0] - p[0]);
                    if !inside(std::array::from_fn(|k| p[k] + f * (q[k] - p[k]))) {
                        return Some(false);
                    }
                }
            }
        }
    }
    Some(before && after)
}

/// Both are flat slabs and neither goes right through the other.
fn apart_only_shallow(a: &Body, b: &Body) -> bool {
    goes_through(a, b) == Some(false) && goes_through(b, a) == Some(false)
}

/// All clashes of `test` among `elems`, ordered by the pair. `progress(done, total)` returning
/// `false` stops with [`Error::Cancelled`], so a part result is never merged.
pub fn coord_find(
    test: &CoordTest,
    elems: &[CoordElem],
    progress: &dyn Fn(usize, usize) -> bool,
) -> Result<Vec<CoordHit>, Error> {
    let r = &test.rules;
    if ![r.tolerance, r.clearance, r.ignore_under].iter().all(|v| v.is_finite() && *v >= 0.0) {
        return Err(Error::Invalid("coordination: distances must be 0 or more".into()));
    }
    let boxes: Vec<Option<(P3, P3)>> = elems.iter().map(|e| bounds(&e.body)).collect();
    let side = |s: &CoordSet| -> Vec<usize> {
        (0..elems.len()).filter(|&i| boxes[i].is_some() && s.takes(&elems[i])).collect()
    };
    let (a, b) = (side(&test.a), side(&test.b));
    let grow = r.clearance;
    let aabb = |i: usize, g: f64| {
        let (lo, hi) = boxes[i].unwrap_or_default();
        Aabb { min: v3(lo[0] - g, lo[1] - g, lo[2] - g), max: v3(hi[0] + g, hi[1] + g, hi[2] + g) }
    };
    let tree = Bvh::build(&b.iter().map(|&i| aabb(i, grow)).collect::<Vec<_>>());
    let ignored: HashSet<(&str, &str)> = r
        .ignore_kinds
        .iter()
        .flat_map(|(x, y)| [(x.as_str(), y.as_str()), (y.as_str(), x.as_str())])
        .collect();
    let contact = r.tolerance.max(CONTACT);
    // a source may give one element in several bodies: they are one clash
    let mut found: BTreeMap<(String, String), CoordHit> = BTreeMap::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let (mut cand, mut looked) = (vec![], 0usize);
    for (n, &i) in a.iter().enumerate() {
        if !progress(n, a.len()) || ddc_geom::cancel::requested() {
            return Err(Error::Cancelled);
        }
        cand.clear();
        tree.query(&aabb(i, 0.0), &mut cand);
        cand.sort_unstable();
        for &c in &cand {
            let j = b[c];
            looked += 1;
            if looked % LOOK == 0 && !progress(n, a.len()) {
                return Err(Error::Cancelled);
            }
            let (x, y) = (&elems[i], &elems[j]);
            if (x.source == y.source && (x.id == y.id || !r.within_source))
                || ignored.contains(&(x.kind.as_str(), y.kind.as_str()))
                || !seen.insert((i.min(j), i.max(j)))
            {
                continue;
            }
            let (one, two) = (std::slice::from_ref(&x.body), std::slice::from_ref(&y.body));
            let (lo, hi, gap, overlap) = match clash_deep(one, two, contact, 1).first() {
                Some(h) => {
                    // a thin body passes `clash_deep` by touching, so the tolerance is asked again of
                    // two flat bodies; of other shapes the box says nothing about the depth
                    let shallow = r.tolerance > CONTACT
                        && (0..3).any(|k| h.max[k] - h.min[k] <= r.tolerance)
                        && apart_only_shallow(&x.body, &y.body);
                    if shallow || (0..3).any(|k| h.max[k] - h.min[k] < r.ignore_under) {
                        continue;
                    }
                    (h.min, h.max, 0.0, true)
                }
                None => {
                    let stop = || !progress(n, a.len()) || ddc_geom::cancel::requested();
                    let near = (r.clearance > 0.0).then(|| nearest(&x.body, &y.body, r.clearance, &stop)).flatten();
                    if r.clearance > 0.0 && stop() {
                        return Err(Error::Cancelled);
                    }
                    let Some((d, p, q)) = near else {
                        continue;
                    };
                    (std::array::from_fn(|k| p[k].min(q[k])), std::array::from_fn(|k| p[k].max(q[k])), d, false)
                }
            };
            let (mut p, mut q) = (CoordRef::of(x), CoordRef::of(y));
            if q.key() < p.key() {
                std::mem::swap(&mut p, &mut q);
            }
            found
                .entry((p.key(), q.key()))
                .and_modify(|h| {
                    h.lo = std::array::from_fn(|k| h.lo[k].min(lo[k]));
                    h.hi = std::array::from_fn(|k| h.hi[k].max(hi[k]));
                    h.gap = h.gap.min(gap);
                    h.overlap |= overlap;
                })
                .or_insert(CoordHit { a: p, b: q, lo, hi, gap, overlap });
        }
    }
    progress(a.len(), a.len());
    Ok(found.into_values().collect())
}

/// The stored clashes after a run by rules of hash `rule`. A pair that is gone becomes "fixed"
/// only when both its sources were loaded, the rules are those that saw it and both elements
/// have ids of their own; else it is "check". "accepted" stays with its author and reason, unless
/// an accepted gap became an overlap.
pub fn coord_merge(
    before: Vec<CoordClash>,
    hits: Vec<CoordHit>,
    run: i64,
    loaded: &BTreeSet<String>,
    rule: &str,
) -> (Vec<CoordClash>, CoordRun) {
    let mut old: BTreeMap<(String, String), CoordClash> =
        before.into_iter().map(|c| ((c.a.key(), c.b.key()), c)).collect();
    let mut sum = CoordRun { run, ..CoordRun::default() };
    let mut out = vec![];
    for h in hits {
        let prev = old.remove(&(h.a.key(), h.b.key()));
        let worse = h.overlap
            && prev.as_ref().is_some_and(|p| p.status == CoordStatus::Accepted && !p.overlap.unwrap_or(p.gap == 0.0));
        let status = match prev.as_ref().map(|p| p.status) {
            None => CoordStatus::New,
            Some(CoordStatus::Accepted) if !worse => CoordStatus::Accepted,
            Some(_) => CoordStatus::Open,
        };
        match status {
            CoordStatus::New => sum.new += 1,
            CoordStatus::Accepted => sum.accepted += 1,
            _ => sum.open += 1,
        }
        let p = prev.unwrap_or_default();
        out.push(CoordClash {
            status,
            was_gap: match status {
                CoordStatus::Accepted => None,
                _ if worse => Some(p.gap),
                _ => p.was_gap,
            },
            by: p.by,
            why: p.why,
            assignee: p.assignee,
            history: p.history,
            rule: rule.to_string(),
            first_run: if status == CoordStatus::New { run } else { p.first_run },
            last_run: run,
            a: h.a,
            b: h.b,
            lo: h.lo,
            hi: h.hi,
            gap: h.gap,
            overlap: Some(h.overlap),
        });
    }
    for (_, mut c) in old {
        if !loaded.contains(&c.a.source) || !loaded.contains(&c.b.source) {
            sum.unchecked += 1;
        } else if c.status == CoordStatus::Accepted {
            sum.accepted += 1;
        } else if c.status != CoordStatus::Fixed && (c.rule != rule || [&c.a, &c.b].into_iter().any(renumbered)) {
            sum.check += 1;
            c.status = CoordStatus::Check;
        } else {
            if c.status != CoordStatus::Fixed {
                sum.fixed += 1;
                c.last_run = run;
            }
            c.status = CoordStatus::Fixed;
        }
        out.push(c);
    }
    out.sort_by_cached_key(|c| (c.a.key(), c.b.key()));
    (out, sum)
}

/// A linked element without an id of its own: its number may name another one after a revision.
fn renumbered(r: &CoordRef) -> bool {
    r.source != HOST && r.id.contains('#')
}

// ---- grouping ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupBy {
    /// The element most clashes share: one duct through forty beams is one issue.
    #[default]
    Element,
    /// Level and the two kinds.
    Level,
    /// The two systems (the kind for anything without one).
    System,
}

impl GroupBy {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "element" => Some(GroupBy::Element),
            "level" => Some(GroupBy::Level),
            "system" => Some(GroupBy::System),
            _ => None,
        }
    }
}

/// Clashes to be solved together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoordGroup {
    /// Stable across runs: the shared element, or the level and kinds, or the systems.
    pub key: String,
    /// Positions in the input list.
    pub items: Vec<usize>,
    pub lo: P3,
    pub hi: P3,
    /// Clashes of the group seen for the first time.
    pub new: usize,
}

fn group_of(key: String, items: Vec<usize>, all: &[CoordClash]) -> CoordGroup {
    let (mut lo, mut hi, mut new) = ([f64::MAX; 3], [f64::MIN; 3], 0);
    for &i in &items {
        lo = std::array::from_fn(|k| lo[k].min(all[i].lo[k]));
        hi = std::array::from_fn(|k| hi[k].max(all[i].hi[k]));
        new += usize::from(all[i].status == CoordStatus::New);
    }
    CoordGroup { key, items, lo, hi, new }
}

/// Groups of the new and open clashes, largest first; each clash is in exactly one group.
pub fn coord_groups(all: &[CoordClash], by: GroupBy) -> Vec<CoordGroup> {
    let live = (0..all.len()).filter(|&i| all[i].live());
    let mut out: Vec<CoordGroup> = match by {
        GroupBy::Element => by_element(all),
        GroupBy::Level | GroupBy::System => {
            let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for i in live {
                let c = &all[i];
                let name = |r: &CoordRef| {
                    if by == GroupBy::System && !r.system.is_empty() { r.system.clone() } else { r.kind.clone() }
                };
                let (mut x, mut y) = (name(&c.a), name(&c.b));
                if y < x {
                    std::mem::swap(&mut x, &mut y);
                }
                let key = if by == GroupBy::Level {
                    let level = if c.a.level.is_empty() { &c.b.level } else { &c.a.level };
                    format!("level:{level}|{x}|{y}")
                } else {
                    format!("system:{x}|{y}")
                };
                map.entry(key).or_default().push(i);
            }
            map.into_iter().map(|(k, v)| group_of(k, v, all)).collect()
        }
    };
    out.sort_by(|p, q| q.items.len().cmp(&p.items.len()).then_with(|| p.key.cmp(&q.key)));
    out
}

/// Greedy cover: take the element with the most clashes not yet grouped, until none is left.
fn by_element(all: &[CoordClash]) -> Vec<CoordGroup> {
    let mut of: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, c) in all.iter().enumerate().filter(|(_, c)| c.live()) {
        of.entry(c.a.key()).or_default().push(i);
        of.entry(c.b.key()).or_default().push(i);
    }
    // ties go to the lower key, so the same list gives the same groups
    let mut heap: BinaryHeap<(usize, std::cmp::Reverse<&String>)> =
        of.iter().map(|(k, v)| (v.len(), std::cmp::Reverse(k))).collect();
    let mut done = vec![false; all.len()];
    let mut out = vec![];
    while let Some((said, std::cmp::Reverse(key))) = heap.pop() {
        let items: Vec<usize> = of[key].iter().copied().filter(|&i| !done[i]).collect();
        if items.len() < said {
            if !items.is_empty() {
                heap.push((items.len(), std::cmp::Reverse(key)));
            }
            continue;
        }
        for &i in &items {
            done[i] = true;
        }
        out.push(group_of(format!("element:{key}"), items, all));
    }
    out
}

/// Camera and six section planes around a box, `margin` metres outside it.
pub fn coord_view(lo: P3, hi: P3, margin: f64) -> Viewpoint {
    let lo: P3 = std::array::from_fn(|k| lo[k] - margin);
    let hi: P3 = std::array::from_fn(|k| hi[k] + margin);
    let target: P3 = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    let size = dot(sub(hi, lo), sub(hi, lo)).sqrt();
    let mut v = Viewpoint::from_orbit(&Orbit {
        target,
        yaw: -std::f64::consts::FRAC_PI_4,
        pitch: std::f64::consts::FRAC_PI_6,
        distance: (size * 1.5).max(2.0),
        fov_y: std::f64::consts::FRAC_PI_4,
        ortho: false,
    });
    for k in 0..3 {
        for (at, sign) in [(lo, -1.0), (hi, 1.0)] {
            let mut p = target;
            p[k] = at[k];
            let mut dir = [0.0; 3];
            dir[k] = sign;
            v.clip.push(ClipPlane { at: p, dir });
        }
    }
    v
}

// ---- stored tests ----

const DDL: &str = "CREATE TABLE IF NOT EXISTS coord_test(name TEXT PRIMARY KEY, def TEXT NOT NULL, \
    run INTEGER NOT NULL DEFAULT 0); \
    CREATE TABLE IF NOT EXISTS coord_clash(test TEXT NOT NULL, ka TEXT NOT NULL, kb TEXT NOT NULL, \
    data TEXT NOT NULL, PRIMARY KEY(test, ka, kb)); \
    CREATE TABLE IF NOT EXISTS coord_source(key TEXT PRIMARY KEY, data TEXT NOT NULL);";

impl Model {
    fn coord_tables(&self) -> Result<(), Error> {
        self.sql().execute_batch(DDL)?;
        Ok(())
    }

    /// Runs `f` as one journal entry whose undo puts back the rows `test` had.
    fn coord_write<T>(&self, kind: &str, test: &str, f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        self.coord_tables()?;
        let db = self.sql();
        db.execute_batch("SAVEPOINT coord")?;
        let run = || -> Result<T, Error> {
            let key = [rusqlite::types::Value::Text(test.to_string())];
            let inv = Inv::default()
                .sql("DELETE FROM coord_clash WHERE test=?1", key.to_vec())
                .sql("DELETE FROM coord_test WHERE name=?1", key.to_vec())
                .restore_where(db, "coord_test", "name=?1", &key)?
                .restore_where(db, "coord_clash", "test=?1", &key)?;
            let before = db.total_changes();
            let out = f()?;
            if db.total_changes() != before {
                log(db, kind, 0, Meta { name: Some(test), old: None, new: None }, &inv)?;
            }
            Ok(out)
        };
        match run() {
            Ok(v) => {
                db.execute_batch("RELEASE coord")?;
                Ok(v)
            }
            Err(e) => {
                let _ = db.execute_batch("ROLLBACK TO coord; RELEASE coord");
                Err(e)
            }
        }
    }

    /// Adds a test or replaces the rules of the one with this name; stored clashes stay.
    pub fn coord_save_test(&self, t: &CoordTest) -> Result<(), Error> {
        if t.name.trim().is_empty() {
            return Err(Error::Invalid("coordination: the test needs a name".into()));
        }
        let def = serde_json::to_string(t)?;
        self.coord_write("coord_test", &t.name, || {
            self.sql().execute(
                "INSERT INTO coord_test(name, def) VALUES (?1, ?2) ON CONFLICT(name) DO UPDATE SET def=?2 \
                 WHERE def<>?2",
                params![t.name, def],
            )?;
            Ok(())
        })
    }

    pub fn coord_tests(&self) -> Result<Vec<CoordTest>, Error> {
        self.coord_tables()?;
        let mut st = self.sql().prepare("SELECT def FROM coord_test ORDER BY name")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|d| -> Result<CoordTest, Error> { Ok(serde_json::from_str(&d?)?) }).collect()
    }

    pub fn coord_delete_test(&self, name: &str) -> Result<(), Error> {
        self.coord_write("coord_delete", name, || {
            self.sql().execute("DELETE FROM coord_clash WHERE test=?1", [name])?;
            self.sql().execute("DELETE FROM coord_test WHERE name=?1", [name])?;
            Ok(())
        })
    }

    pub fn coord_clashes(&self, test: &str) -> Result<Vec<CoordClash>, Error> {
        self.coord_tables()?;
        let mut st = self.sql().prepare("SELECT data FROM coord_clash WHERE test=?1 ORDER BY ka, kb")?;
        let rows = st.query_map([test], |r| r.get::<_, String>(0))?;
        rows.map(|d| -> Result<CoordClash, Error> { Ok(serde_json::from_str(&d?)?) }).collect()
    }

    fn coord_put(&self, test: &str, c: &CoordClash) -> Result<(), Error> {
        self.sql()
            .prepare_cached("INSERT OR REPLACE INTO coord_clash(test, ka, kb, data) VALUES (?1,?2,?3,?4)")?
            .execute(params![test, c.a.key(), c.b.key(), serde_json::to_string(c)?])?;
        Ok(())
    }

    /// Merges the hits of a run of `test` with what is stored; `loaded` names the sources that
    /// were read for it.
    pub fn coord_store(&self, test: &str, hits: Vec<CoordHit>, loaded: &BTreeSet<String>) -> Result<CoordRun, Error> {
        let before = self.coord_clashes(test)?;
        let row: Option<(i64, String)> = self
            .sql()
            .query_row("SELECT run, def FROM coord_test WHERE name=?1", [test], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((run, def)) = row else {
            return Err(Error::Invalid(format!("coordination: no test '{test}'")));
        };
        let rule = serde_json::from_str::<CoordTest>(&def)?.rule_hash();
        let (all, sum) = coord_merge(before, hits, run + 1, loaded, &rule);
        self.coord_write("coord_run", test, || {
            for c in &all {
                self.coord_put(test, c)?;
            }
            self.sql().execute("UPDATE coord_test SET run=?2 WHERE name=?1", params![test, sum.run])?;
            Ok(sum)
        })
    }

    /// Accepts (`why` is required) or reopens the clashes with these pair keys. Returns how many.
    pub fn coord_accept(
        &self,
        test: &str,
        pairs: &[(String, String)],
        accept: bool,
        by: &str,
        why: &str,
    ) -> Result<usize, Error> {
        if accept && (by.trim().is_empty() || why.trim().is_empty()) {
            return Err(Error::Invalid("coordination: accepting needs who and why".into()));
        }
        let want: HashSet<&(String, String)> = pairs.iter().collect();
        let all = self.coord_clashes(test)?;
        self.coord_write(if accept { "coord_accept" } else { "coord_reopen" }, test, || {
            let mut n = 0;
            for mut c in all {
                if !want.contains(&(c.a.key(), c.b.key())) || c.status == CoordStatus::Fixed {
                    continue;
                }
                c.status = if accept { CoordStatus::Accepted } else { CoordStatus::Open };
                c.by = if accept { by.trim().to_string() } else { String::new() };
                c.why = if accept { why.trim().to_string() } else { String::new() };
                c.was_gap = None;
                c.note(by.trim(), if accept { "accepted" } else { "open" }, why.trim(), crate::topics::now_secs());
                self.coord_put(test, &c)?;
                n += 1;
            }
            Ok(n)
        })
    }

    /// Gives the clashes of these pair keys to a person and adds a comment to their history.
    pub fn coord_review(
        &self,
        test: &str,
        pairs: &[(String, String)],
        assignee: Option<&str>,
        comment: Option<&str>,
        by: &str,
    ) -> Result<usize, Error> {
        let comment = comment.map(str::trim).filter(|c| !c.is_empty());
        let want: HashSet<&(String, String)> = pairs.iter().collect();
        let all = self.coord_clashes(test)?;
        self.coord_write("coord_review", test, || {
            let at = crate::topics::now_secs();
            let mut n = 0;
            for mut c in all {
                if !want.contains(&(c.a.key(), c.b.key())) {
                    continue;
                }
                let before = c.clone();
                if let Some(to) = assignee.map(str::trim).filter(|a| *a != c.assignee) {
                    c.assignee = to.to_string();
                    c.note(by.trim(), "assigned", to, at);
                }
                if let Some(text) = comment {
                    c.note(by.trim(), "comment", text, at);
                }
                if c != before {
                    self.coord_put(test, &c)?;
                    n += 1;
                }
            }
            Ok(n)
        })
    }

    /// Whether an issue of this project was made from a group of the test.
    pub fn coord_has_issues(&self, test: &str) -> Result<bool, Error> {
        let all = self.coord_clashes(test)?;
        for by in [GroupBy::Element, GroupBy::Level, GroupBy::System] {
            for g in coord_groups(&all, by) {
                if self.topic_by_source("clash", &format!("{test}/{}", g.key))?.is_some() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Takes the assignees and comments of the issues made from this test's groups, as they come
    /// back from another program, into the clashes of those groups. Says how many clashes changed.
    pub fn coord_take_issues(&self, test: &str) -> Result<usize, Error> {
        let all = self.coord_clashes(test)?;
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for by in [GroupBy::Element, GroupBy::Level, GroupBy::System] {
            for g in coord_groups(&all, by) {
                groups.insert(format!("{test}/{}", g.key), g.items);
            }
        }
        let mut taken: BTreeMap<usize, CoordClash> = BTreeMap::new();
        for (key, items) in groups {
            let Some(id) = self.topic_by_source("clash", &key)? else { continue };
            let topic = self.topic_get(id)?;
            for i in items {
                let c = taken.entry(i).or_insert_with(|| all[i].clone());
                // what was given to a person here after the issue was last touched stays
                let newer = c.history.iter().any(|h| h.what == "assigned" && h.at >= topic.modified);
                if !newer && !topic.assignee.is_empty() && topic.assignee != c.assignee {
                    c.assignee = topic.assignee.clone();
                    c.note(&topic.author, "assigned", &topic.assignee, topic.modified);
                }
                for m in &topic.comments {
                    if !c.history.iter().any(|h| h.what == "comment" && h.at == m.ts && h.text == m.text) {
                        c.note(&m.author, "comment", &m.text, m.ts);
                    }
                }
            }
        }
        taken.retain(|&i, c| *c != all[i]);
        let n = taken.len();
        self.coord_write("coord_review", test, || {
            for c in taken.values() {
                self.coord_put(test, c)?;
            }
            Ok(n)
        })
    }

    /// Reading creates nothing: a project that never set one stays as it is.
    pub fn coord_sources(&self) -> Result<BTreeMap<String, CoordSource>, Error> {
        let there: Option<i64> = self
            .sql()
            .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='coord_source'", [], |r| r.get(0))
            .optional()?;
        if there.is_none() {
            return Ok(BTreeMap::new());
        }
        let mut st = self.sql().prepare("SELECT key, data FROM coord_source")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.map(|r| -> Result<(String, CoordSource), Error> {
            let (key, data) = r?;
            Ok((key, serde_json::from_str(&data)?))
        })
        .collect()
    }

    /// Stores the discipline name and colour of one model: one undo step.
    pub fn coord_set_source(&self, key: &str, source: &CoordSource) -> Result<(), Error> {
        self.coord_tables()?;
        let db = self.sql();
        let data = serde_json::to_string(source)?;
        db.execute_batch("SAVEPOINT coord")?;
        let run = || -> Result<(), Error> {
            let at = [rusqlite::types::Value::Text(key.to_string())];
            let inv = Inv::default()
                .sql("DELETE FROM coord_source WHERE key=?1", at.to_vec())
                .restore_where(db, "coord_source", "key=?1", &at)?;
            let n = db.execute(
                "INSERT INTO coord_source(key, data) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET data=?2 \
                 WHERE data<>?2",
                params![key, data],
            )?;
            if n > 0 {
                log(db, "coord_source", 0, Meta { name: Some(key), old: None, new: None }, &inv)?;
            }
            Ok(())
        };
        match run() {
            Ok(()) => Ok(db.execute_batch("RELEASE coord")?),
            Err(e) => {
                let _ = db.execute_batch("ROLLBACK TO coord; RELEASE coord");
                Err(e)
            }
        }
    }

    /// The issue of a group, with its view and both elements of every pair; the same group asked
    /// again gives the same issue.
    pub fn coord_issue(
        &self,
        test: &str,
        group: &CoordGroup,
        all: &[CoordClash],
        title: &str,
        author: &str,
    ) -> Result<i64, Error> {
        let key = format!("{test}/{}", group.key);
        if let Some(id) = self.topic_by_source("clash", &key)? {
            return Ok(id);
        }
        let mut seen = HashSet::new();
        let mut elements = vec![];
        for r in group.items.iter().filter_map(|&i| all.get(i)).flat_map(|c| [&c.a, &c.b]) {
            if seen.insert(r.key()) && !r.id.contains('#') {
                elements.push(TopicElem::external(&r.id));
            }
        }
        self.topic_add(&Topic {
            title: title.to_string(),
            author: author.to_string(),
            source: "clash".into(),
            source_key: key,
            viewpoint: Some(coord_view(group.lo, group.hi, 0.5)),
            elements,
            ..Topic::default()
        })
    }
}

#[cfg(test)]
mod tests;
