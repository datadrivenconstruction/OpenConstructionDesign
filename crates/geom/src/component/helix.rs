// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An outline (r, h) carried round an axis on a helix. It stays in the axial plane, so pitch,
//! flank angles and diameters read true. With a core the round rod and its ridges are one shell,
//! built without a boolean; without a core the outline alone turns.

use super::{gerr, num, prof, seg_for, Lod, Mb, MAX_SWEPT};
use crate::component::expr::{LENGTH, NUMBER};
use crate::component::sweep::Helix;
use crate::component::{look, Axis, Expr, FamilyError, Profile, Resolved};
use crate::math::{v2, v3, V2, V3};
use std::collections::{HashMap, HashSet};
use std::f64::consts::{PI, TAU};

/// Share of the ridge height left at the very end of a run-out, so no face folds to a line.
const STUB: f64 = 0.02;

/// Share of a run-out at the very end over which an outline that leans back has radial flanks: a
/// stub that leans back would run through itself.
const UPRIGHT: f64 = 0.25;

/// Medium keeps ridges that stand this part of the core radius or more above it (worms, flights),
const TALL: f64 = 0.5;
/// while all the turns stay within this many triangles.
const MEDIUM_TRIS: usize = 10_000;

/// A helical sweep as it is drawn, and its measures, the same at every level.
pub(super) struct Turned {
    pub m: Mb,
    pub vol: f64,
    pub area: f64,
    /// Largest radius.
    pub far: f64,
    /// Drawn with its ridges, not as the rod at their crest.
    pub ridged: bool,
    /// Why the ridges asked for are not drawn.
    pub note: Option<String>,
}

/// One pitch of the ridge line and, for each point, how far along the axis it stands off flanks
/// that never lean back.
struct Line {
    c: Vec<V2>,
    lean: Vec<f64>,
}

struct Turns {
    pitch: f64,
    starts: usize,
    a: f64,
    b: f64,
    /// Loss of radius per length along the axis.
    slope: f64,
    run: [f64; 2],
    left: bool,
    dir: Axis,
    at: [f64; 2],
}

/// Millimetres for a message; `up` rounds up, so a least value still works.
fn mm(v: f64, up: bool) -> String {
    let k = v * 1e6;
    let k = if up { (k - 1e-3).ceil() } else { (k + 1e-3).floor() };
    format!("{} mm", k / 1e3)
}

impl Turns {
    fn lead(&self) -> f64 {
        self.pitch * self.starts as f64
    }

    /// Height of the ridge at `z`, 0 to 1.
    fn rise(&self, z: f64) -> f64 {
        let part = |run: f64, d: f64| if run > 0.0 { STUB + (1.0 - STUB) * d / run } else { 1.0 };
        part(self.run[0], z - self.a).min(part(self.run[1], self.b - z)).clamp(STUB, 1.0)
    }

    /// Share of its lean an outline that leans back has at `z`, 0 to 1.
    fn lean(&self, z: f64) -> f64 {
        let part = |run: f64, d: f64| if run > 0.0 { (d / run - UPRIGHT) / (1.0 - UPRIGHT) } else { 1.0 };
        part(self.run[0], z - self.a).min(part(self.run[1], self.b - z)).clamp(0.0, 1.0)
    }

    /// Growth of `rise` and of `lean` along the axis.
    fn grades(&self, z: f64) -> (f64, f64) {
        let (run, d, s) = if z < self.a + self.run[0] {
            (self.run[0], z - self.a, 1.0)
        } else if z > self.b - self.run[1] {
            (self.run[1], self.b - z, -1.0)
        } else {
            return (0.0, 0.0);
        };
        (s * (1.0 - STUB) / run, if d > UPRIGHT * run { s / ((1.0 - UPRIGHT) * run) } else { 0.0 })
    }

    /// Where a point that leans by `off` comes to stand, from its place `z` on radial flanks.
    fn leant(&self, z: f64, off: f64) -> f64 {
        if off == 0.0 || (self.lean(z) == 0.0 && self.lean(z + off) == 0.0) {
            return z;
        }
        if self.lean(z + off) == 1.0 {
            return z + off;
        }
        let (mut lo, mut hi) = (z - off.abs(), z + off.abs());
        for _ in 0..60 {
            let m = (lo + hi) / 2.0;
            if m - off * self.lean(m) < z { lo = m } else { hi = m }
        }
        (lo + hi) / 2.0
    }

    /// Integral over the length, exact for a polynomial of degree 5 or less between the run-outs.
    fn over(&self, f: impl Fn(f64) -> f64) -> f64 {
        let (a, b, [p, q]) = (self.a, self.b, self.run);
        [a, a + UPRIGHT * p, a + p, b - q, b - UPRIGHT * q, b].windows(2).map(|w| gauss(w[0], w[1], &f)).sum()
    }

    /// From (r cos, r sin, along the axis) to the component; the outline of dir y is mirrored.
    fn place(&self, m: &mut Mb) {
        let s = if self.left == (self.dir == Axis::Y) { 1.0 } else { -1.0 };
        let [c, d] = self.at;
        for p in &mut m.pos {
            let (x, y, z) = (c + p.x, d + s * p.y, p.z);
            *p = match self.dir {
                Axis::Z => v3(x, y, z),
                Axis::X => v3(z, x, y),
                Axis::Y => v3(x, z, y),
            };
        }
        if self.left {
            m.flip();
        }
    }
}

fn gauss(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let (m, h, x) = ((a + b) / 2.0, (b - a) / 2.0, 0.6f64.sqrt());
    h * (5.0 * f(m - h * x) + 8.0 * f(m) + 5.0 * f(m + h * x)) / 9.0
}

fn turns(hx: &Helix, r: &Resolved, name: &str) -> Result<Turns, FamilyError> {
    let l = |e: &Expr| num(e, r, LENGTH, name);
    let n = |e: &Option<Expr>, d: f64| e.as_ref().map_or(Ok(d), |e| num(e, r, NUMBER, name));
    let bad = |m: String| Err(gerr(name, m));
    let pitch = l(&hx.pitch)?;
    if pitch.is_nan() || pitch <= 1e-9 {
        return bad(format!("helix({}): the pitch is a length above 0; the word left turns it the other way", mm(pitch, false)));
    }
    let starts = n(&hx.starts, 1.0)?;
    if starts.is_nan() || (starts - starts.round()).abs() > 1e-9 || !(1.0..=1000.0).contains(&starts.round()) {
        return bad(format!("starts({starts}): a whole number from 1; starts({}) works", starts.round().clamp(1.0, 1000.0)));
    }
    let (a, b) = (l(&hx.range[0])?, l(&hx.range[1])?);
    let (a, b) = (a.min(b), a.max(b));
    if (b - a).is_nan() || b - a <= 1e-9 {
        return bad("the helix has no length: z(from, to) are equal".into());
    }
    let run = match hx.runout.as_slice() {
        [] => [0.0; 2],
        [x] => [l(x)?; 2],
        [x, y, ..] => [l(x)?, l(y)?],
    };
    if run.iter().any(|x| x.is_nan() || *x < 0.0) {
        return bad(format!("runout({}, {}) are lengths of 0 or more", mm(run[0], false), mm(run[1], false)));
    }
    if run[0] + run[1] > (b - a) * (1.0 + 1e-9) {
        return bad(format!(
            "runout({}, {}) is longer than the helix of {}; up to {} at each end works",
            mm(run[0], false), mm(run[1], false), mm(b - a, false), mm((b - a) / 2.0, false)
        ));
    }
    let slope = n(&hx.taper, 0.0)? / 2.0;
    let at = [l(&hx.axis[0])?, l(&hx.axis[1])?];
    Ok(Turns { pitch, starts: starts.round() as usize, a, b, slope, run, left: hx.left, dir: hx.dir, at })
}

/// A taper that would close the radius `r` somewhere from `a` to `b`; the one it names leaves a
/// tenth of the radius.
fn closes(t: &Turns, r: f64, a: f64, b: f64, name: &str) -> Result<(), FamilyError> {
    match [a, b].into_iter().find(|z| r - t.slope * z <= 1e-6) {
        Some(z) => Err(gerr(name, format!(
            "taper({}) brings the radius {} to nothing at {} along the axis; a taper of {} works",
            2.0 * t.slope, mm(r, false), mm(z, false), t.slope.signum() * (1.8e4 * r / z.abs() + 1e-6).floor() / 1e4
        ))),
        None => Ok(()),
    }
}

fn too_wide(t: &Turns, w: f64, name: &str) -> FamilyError {
    gerr(name, format!(
        "the outline is {} long along the axis and the pitch {}: its turns run into one another; a pitch of {} or an outline of {} works",
        mm(w, false), mm(t.pitch, false), mm(w * 1.05, true), mm(t.pitch / 1.05, false)
    ))
}

/// Distance from `p` to the segment `a`-`b`.
fn off(p: V2, a: V2, b: V2) -> f64 {
    let d = b - a;
    let k = ((p - a).dot(d) / d.dot(d).max(1e-300)).clamp(0.0, 1.0);
    (p - (a + d * k)).len()
}

/// Whether one turn of the ridge line meets the next one, `up` further along the axis; a shared
/// foot (`joined`) is no contact.
fn meets(c: &[V2], up: f64, joined: bool) -> bool {
    let e = up * 1e-7;
    let next: Vec<V2> = c.iter().map(|p| v2(p.x, p.y + up)).collect();
    let side = |a: V2, b: V2, p: V2| (b - a).cross(p - a);
    let foot = |p: V2| joined && ((p - c[c.len() - 1]).len() < e || (p - next[0]).len() < e);
    c.windows(2).any(|s| {
        next.windows(2).any(|t| {
            let cross = side(s[0], s[1], t[0]) * side(s[0], s[1], t[1]) < 0.0 && side(t[0], t[1], s[0]) * side(t[0], t[1], s[1]) < 0.0;
            let touch = s.iter().any(|p| !foot(*p) && off(*p, t[0], t[1]) < e) || t.iter().any(|p| !foot(*p) && off(*p, s[0], s[1]) < e);
            (cross && !(joined && std::ptr::eq(s, &c[c.len() - 2..]) && std::ptr::eq(t, &next[..2]))) || touch
        })
    })
}

/// The part of the outline beyond the core, foot to foot along the axis; the last foot is left
/// out when it is the first of the next turn (the flag).
fn ridge(pts: &[V2], core: f64, t: &Turns, name: &str) -> Result<(Vec<V2>, bool), FamilyError> {
    let bad = |m: String| Err(gerr(name, m));
    let n = pts.len();
    let out: Vec<bool> = pts.iter().map(|p| p.x > core + 1e-8).collect();
    let (lo, hi) = pts.iter().fold((f64::MAX, 0.0f64), |s, p| (s.0.min(p.x), s.1.max(p.x)));
    if out.iter().all(|x| *x) {
        return bad(format!("the outline starts {} from the axis and the core ends at {}; core({}) works", mm(lo, false), mm(core, false), mm(lo, true)));
    }
    if !out.iter().any(|x| *x) {
        return bad(format!("the outline reaches {} from the axis, inside the core of {}; a core of {} works", mm(hi, false), mm(core, false), mm((lo.max(0.0) + hi) / 2.0, false)));
    }
    let firsts: Vec<usize> = (0..n).filter(|&i| out[i] && !out[(i + n - 1) % n]).collect();
    if firsts.len() > 1 {
        return bad(format!("the outline leaves the core of {} {} times; draw one ridge that leaves it once and turn the others by starts()", mm(core, false), firsts.len()));
    }
    let foot = |a: V2, b: V2| v2(core, a.y + (b.y - a.y) * ((core - a.x) / (b.x - a.x)));
    let first = firsts[0];
    let mut c = vec![foot(pts[(first + n - 1) % n], pts[first])];
    let mut k = first;
    while out[k % n] {
        c.push(pts[k % n]);
        k += 1;
    }
    c.push(foot(pts[(k + n - 1) % n], pts[k % n]));
    c.dedup_by(|a, b| (*a - *b).len() < 1e-8);
    let base = c[c.len() - 1].y - c[0].y;
    let tall = c.iter().fold((f64::MAX, f64::MIN), |s, p| (s.0.min(p.y), s.1.max(p.y)));
    let joined = (t.pitch - base).abs() <= 1e-6 * t.pitch;
    if c.len() < 3 || base <= 0.0 || base > t.pitch * (1.0 + 1e-6) || meets(&c, t.pitch, joined) {
        return Err(too_wide(t, tall.1 - tall.0, name));
    }
    if joined {
        c.pop();
    }
    Ok((c, joined))
}

/// `c` with its lean; `joined`: the last foot is the first of the next turn.
fn lined(c: Vec<V2>, joined: bool, t: &Turns, name: &str) -> Result<Line, FamilyError> {
    let (first, m) = (c[0].y, c.len());
    let last = if joined { first + t.pitch } else { c[m - 1].y.max(first) };
    let mut top = first;
    let lean: Vec<f64> = c
        .iter()
        .map(|p| {
            top = top.max(p.y.clamp(first, last));
            if t.run == [0.0; 2] { 0.0 } else { p.y - top }
        })
        .collect();
    let most = lean.iter().fold(0.0f64, |s, x| s.max(x.abs()));
    let least = (2.0 * most).max(t.lead() / 8.0);
    match t.run.into_iter().find(|x| most > 0.0 && *x > 0.0 && *x < least * (1.0 - 1e-6)) {
        Some(x) => Err(gerr(name, format!(
            "runout({}) is too short for an outline that leans back by {}; a run-out of {} works, or 0",
            mm(x, false), mm(most, false), mm(least, true)
        ))),
        None => Ok(Line { c, lean }),
    }
}

/// The ridge line and the root between two ridges moved out by `by`, sides parallel.
fn cleared(c: &[V2], by: f64, t: &Turns, name: &str) -> Result<Vec<V2>, FamilyError> {
    let m = c.len();
    let seg: Vec<(V2, f64)> = (0..m)
        .map(|k| {
            let next = if k + 1 == m { v2(c[0].x, c[0].y + t.pitch) } else { c[k + 1] };
            let d = next - c[k];
            (d * (1.0 / d.len()), d.len())
        })
        .collect();
    let mitre: Vec<V2> = (0..m)
        .map(|k| {
            let normal = |d: V2| v2(d.y, -d.x);
            let (p, q) = (normal(seg[(k + m - 1) % m].0), normal(seg[k].0));
            (p + q) * (1.0 / (1.0 + p.dot(q)).max(1e-9))
        })
        .collect();
    let most = (0..m)
        .filter_map(|k| {
            let s = (mitre[(k + 1) % m] - mitre[k]).dot(seg[k].0);
            (s < -1e-12).then(|| -seg[k].1 / s)
        })
        .fold(f64::MAX, f64::min);
    if by >= most * (1.0 - 1e-6) {
        return Err(gerr(name, format!("clear({}) closes the groove between two turns; clear({}) works", mm(by, false), mm(most * 0.9, false))));
    }
    Ok(c.iter().zip(&mitre).map(|(p, d)| *p + *d * by).collect())
}

/// The shell of rod and ridges while it is cut at its ends.
struct Net<'a> {
    t: &'a Turns,
    line: &'a Line,
    n: usize,
    q0: f64,
    snap: f64,
    pos: Vec<V3>,
    seen: HashMap<(usize, usize), u32>,
    cuts: HashMap<(u32, u32, bool), u32>,
}

impl Net<'_> {
    /// Column 0 follows column n - 1, `starts` turns of the ridge further on.
    fn key(&self, j: usize, g: usize) -> (usize, usize) {
        if j == self.n { (0, g + self.t.starts * self.line.c.len()) } else { (j, g) }
    }

    fn z(&self, k: (usize, usize)) -> f64 {
        let m = self.line.c.len();
        let off = self.line.lean[k.1 % m];
        let z = self.line.c[k.1 % m].y - off + self.t.pitch * (self.q0 + (k.1 / m) as f64) + self.t.lead() * k.0 as f64 / self.n as f64;
        let z = self.t.leant(z, off);
        [self.t.a, self.t.b].into_iter().find(|e| (z - e).abs() < self.snap).unwrap_or(z)
    }

    fn vert(&mut self, k: (usize, usize)) -> u32 {
        if let Some(&i) = self.seen.get(&k) {
            return i;
        }
        let (r, th) = (self.line.c[k.1 % self.line.c.len()].x, TAU * k.0 as f64 / self.n as f64);
        self.pos.push(v3(r * th.cos(), r * th.sin(), self.z(k)));
        let i = self.pos.len() as u32 - 1;
        self.seen.insert(k, i);
        i
    }

    /// The part of a convex face above the lower end or below the upper one.
    fn clip(&mut self, face: &[u32], top: bool) -> Vec<u32> {
        let at = if top { self.t.b } else { self.t.a };
        let inner = |z: f64| if top { at - z } else { z - at };
        let mut out = vec![];
        for (i, &u) in face.iter().enumerate() {
            let v = face[(i + 1) % face.len()];
            let (du, dv) = (inner(self.pos[u as usize].z), inner(self.pos[v as usize].z));
            if du >= 0.0 {
                out.push(u);
            }
            if (du > 0.0 && dv < 0.0) || (du < 0.0 && dv > 0.0) {
                let (lo, hi) = (u.min(v), u.max(v));
                let x = match self.cuts.get(&(lo, hi, top)) {
                    Some(&x) => x,
                    None => {
                        let (p, q) = (self.pos[lo as usize], self.pos[hi as usize]);
                        let s = p + (q - p) * ((at - p.z) / (q.z - p.z));
                        self.pos.push(v3(s.x, s.y, at));
                        let x = self.pos.len() as u32 - 1;
                        self.cuts.insert((lo, hi, top), x);
                        x
                    }
                };
                out.push(x);
            }
        }
        out
    }
}

/// Lid over a counter-clockwise ring round the axis; `down`: facing back along it.
fn lid(m: &mut Mb, ring: &[u32], down: bool) -> bool {
    let p: Vec<V2> = ring.iter().map(|i| v2(m.pos[*i as usize].x, m.pos[*i as usize].y)).collect();
    let n = p.len();
    let tris: Vec<[u32; 3]> = if (0..n).all(|i| p[i].cross(p[(i + 1) % n]) > 1e-9 * p[i].len() * p[(i + 1) % n].len()) {
        let mid = m.v(v3(0.0, 0.0, m.pos[ring[0] as usize].z));
        (0..n).map(|i| [ring[i], ring[(i + 1) % n], mid]).collect()
    } else {
        match crate::mesh_ops::triangulate_region(&p, &[]) {
            Some(t) => t.into_iter().map(|t| t.map(|i| ring[i])).collect(),
            None => return false,
        }
    };
    m.tris.extend(tris.into_iter().map(|[a, b, c]| if down { [a, c, b] } else { [a, b, c] }));
    true
}

/// Rod and ridges in one body with `n` columns; None when an end does not close.
fn shell(t: &Turns, line: &Line, core: f64, n: usize) -> Option<Mb> {
    let c = &line.c;
    let (m, lead) = (c.len(), t.lead());
    let (lo, hi) = c.iter().fold((f64::MAX, f64::MIN), |s, p| (s.0.min(p.y), s.1.max(p.y)));
    let q0 = ((t.a - lead - hi) / t.pitch).floor() - 1.0;
    let rows = (((t.b - lo) / t.pitch).ceil() - q0) as usize + 2;
    let snap = (1e-2 * t.pitch.min(lead / n as f64)).min((t.b - t.a) / 4.0);
    let mut net = Net { t, line, n, q0, snap, pos: vec![], seen: HashMap::new(), cuts: HashMap::new() };
    let mut out = Mb::default();
    for j in 0..n {
        // one column of the thread: the caller tells a stop from ends that do not close
        if crate::cancel::requested() {
            return None;
        }
        let made = out.tris.len();
        for g in 0..rows * m {
            let k = [net.key(j, g), net.key(j, g + 1), net.key(j + 1, g + 1), net.key(j + 1, g)];
            let z = k.map(|k| net.z(k));
            if z.iter().all(|z| *z <= t.a) || z.iter().all(|z| *z >= t.b) {
                continue;
            }
            let [a, b, x, d] = k.map(|k| net.vert(k));
            // both flanks bend along lines from root to crest, so the ridge keeps its volume
            let grows = c[(g + 1) % m].x >= c[g % m].x;
            for f in if grows { [[a, d, x], [a, x, b]] } else { [[a, d, b], [b, d, x]] } {
                let z = f.map(|i| net.pos[i as usize].z);
                if z.iter().all(|z| *z <= t.a) || z.iter().all(|z| *z >= t.b) {
                    continue;
                }
                let f = net.clip(&f, false);
                let f = net.clip(&f, true);
                (2..f.len()).for_each(|i| out.tris.push([f[0], f[i - 1], f[i]]));
            }
        }
        crate::cancel::charge(out.tris.len() - made);
    }
    // cut points come in between: only the ones a face kept stay
    let mut ids: HashMap<u32, u32> = HashMap::new();
    for i in out.tris.iter_mut().flatten() {
        *i = *ids.entry(*i).or_insert_with(|| {
            let p = net.pos[*i as usize];
            let r = p.x.hypot(p.y);
            let k = (core - t.slope * p.z + (r - core) * t.rise(p.z)) / r;
            out.pos.push(v3(p.x * k, p.y * k, p.z));
            out.pos.len() as u32 - 1
        });
    }
    let edges: HashSet<(u32, u32)> = out.tris.iter().flat_map(|t| (0..3).map(move |k| (t[k], t[(k + 1) % 3]))).collect();
    let mut rim: Vec<(u32, u32)> = edges.iter().filter(|e| !edges.contains(&(e.1, e.0))).copied().collect();
    rim.sort_unstable();
    let mut next: HashMap<u32, u32> = rim.iter().copied().collect();
    if next.len() != rim.len() {
        return None;
    }
    let mut lids = [false; 2];
    for (s, _) in rim {
        let Some(mut v) = next.remove(&s) else { continue };
        let mut ring = vec![s];
        while v != s {
            ring.push(v);
            v = next.remove(&v)?;
        }
        let z = out.pos[s as usize].z;
        let down = z == t.a;
        if lids[down as usize] || ring.len() < 3 || ring.iter().any(|i| out.pos[*i as usize].z != z) {
            return None;
        }
        // the lid takes every rim edge the other way round
        if !down {
            ring.reverse();
        }
        if !lid(&mut out, &ring, down) {
            return None;
        }
        lids[down as usize] = true;
    }
    (lids == [true; 2]).then_some(out)
}

/// The rod at the crest of the ridges, its ends narrowed over the run-outs.
fn rod(t: &Turns, core: f64, crest: f64, n: usize) -> Mb {
    let mut m = Mb::default();
    let mut zs = vec![t.a, t.a + t.run[0], t.b - t.run[1], t.b];
    zs.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
    let rings: Vec<Vec<u32>> = zs
        .iter()
        .map(|&z| {
            let r = core - t.slope * z + (crest - core) * t.rise(z);
            (0..n).map(|k| TAU * k as f64 / n as f64).map(|a| m.v(v3(r * a.cos(), r * a.sin(), z))).collect()
        })
        .collect();
    rings.windows(2).for_each(|w| super::sides(&mut m, &w[0], &w[1]));
    lid(&mut m, &rings[0], true);
    lid(&mut m, &rings[rings.len() - 1], false);
    m
}

/// The body of a helical sweep. Fine shows the ridges, medium only tall ones, else one with a core
/// is the rod at their crest; so it is with `plain`, and where the turns are too many to draw.
pub(super) fn body(profile: &Profile, hx: &Helix, r: &Resolved, lod: Lod, plain: bool, name: &str) -> Result<Turned, FamilyError> {
    let t = turns(hx, r, name)?;
    let line = |n: usize| -> Result<(Vec<V2>, f64, V2), FamilyError> {
        let p = prof(profile, r, n, name)?;
        if !p.hole.is_empty() {
            return Err(gerr(name, "a helix takes one full outline, not a ring or frame"));
        }
        Ok((p.pts, p.area, p.centroid))
    };
    let Some(core) = &hx.core else {
        return coil(profile, hx, &t, r, lod, name, &line);
    };
    let core = num(core, r, LENGTH, name)?;
    if core.is_nan() || core <= 1e-6 {
        return Err(gerr(name, format!("core({}) is the radius the ridges stand on, above 0", mm(core, false))));
    }
    let by = hx.clear.as_ref().map_or(Ok(0.0), |e| num(e, r, LENGTH, name))?;
    if by.is_nan() || by < 0.0 {
        return Err(gerr(name, format!("clear({}) is a distance of 0 or more", mm(by, false))));
    }
    closes(&t, core, t.a, t.b, name)?;
    let made = |n: usize| -> Result<Line, FamilyError> {
        let (c, joined) = ridge(&line(n)?.0, core, &t, name)?;
        lined(if by > 0.0 { cleared(&c, by, &t, name)? } else { c }, joined, &t, name)
    };
    let c = made(if lod == Lod::Fine { 32 } else { 16 })?;
    let (rod_r, crest) = (core + by, c.c.iter().map(|q| q.x).fold(f64::MIN, f64::max));
    let n = look::scale_segments(lod.segments(), crest - by).max(12);
    let ridges = (t.b - t.a) / t.pitch;
    let points = (n * c.c.len()) as f64 * (ridges + t.starts as f64);
    let (asked, fits) = match lod {
        _ if plain => (false, true),
        Lod::Fine => (true, points <= MAX_SWEPT as f64),
        Lod::Medium => (crest - rod_r >= TALL * rod_r, 2.0 * points <= MEDIUM_TRIS as f64),
        Lod::Coarse => (false, true),
    };
    let shown = if asked && fits { shell(&t, &c, rod_r, n) } else { None };
    let note = (asked && lod == Lod::Fine && shown.is_none()).then(|| {
        let why = if fits { "their ends do not close".into() } else { format!("{} turns are too many to draw", (ridges - 1e-9).ceil()) };
        format!("{name}: the plain rod stands for its ridges, {why}; volume and area are those of the ridges")
    });
    let ridged = shown.is_some();
    let mut m = shown.unwrap_or_else(|| rod(&t, rod_r, crest, n));
    t.place(&mut m);
    // one fixed outline over one pitch, so the measures are the same at every level
    let mut v = made(96)?;
    v.c.push(v2(v.c[0].x, v.c[0].y + t.pitch));
    v.lean.push(v.lean[0]);
    let steps: Vec<Step> = (1..v.c.len())
        .map(|k| {
            let (p, q) = (v.c[k - 1], v.c[k]);
            Step { h: [p.x - rod_r, q.x - rod_r], up: q.y - p.y, lean: [v.lean[k - 1], v.lean[k]] }
        })
        .collect();
    // means over one pitch of the ridge height and of its square, with radial flanks and as drawn
    let mean = |f: fn(f64, f64) -> f64| {
        let sum = |k: f64| steps.iter().map(|s| f(s.h[0], s.h[1]) * s.along(k)).sum::<f64>() / t.pitch;
        [sum(0.0), sum(1.0)]
    };
    let (one, two) = (mean(|p, q| (p + q) / 2.0), mean(|p, q| (p * p + p * q + q * q) / 3.0));
    let section = |z: f64| {
        let (r, f, k) = (rod_r - t.slope * z, t.rise(z), t.lean(z));
        let at = |m: [f64; 2]| m[0] + (m[1] - m[0]) * k;
        PI * (r * r + 2.0 * r * f * at(one) + f * f * at(two))
    };
    let per = TAU / t.lead();
    let skin = |s: &Step, k: f64, z: f64| {
        let (f, (g, lg), h) = (t.rise(z), t.grades(z), s.h[0] + (s.h[1] - s.h[0]) * k);
        let (r, dr) = (rod_r - t.slope * z + h * f, h * g - t.slope);
        let (out, up) = ((s.h[1] - s.h[0]) * f, s.along(t.lean(z)));
        let turn = 1.0 - (s.lean[0] + (s.lean[1] - s.lean[0]) * k) * lg;
        ((r * up * per).powi(2) + out * out + (r * per * (out * turn + up * dr)).powi(2)).sqrt()
    };
    let sides: f64 = steps.iter().map(|s| gauss(0.0, 1.0, |k| t.over(|z| skin(s, k, z)))).sum();
    Ok(Turned {
        m,
        vol: t.over(section),
        area: t.starts as f64 * sides + section(t.a) + section(t.b),
        far: crest - (t.slope * t.a).min(t.slope * t.b),
        ridged,
        note,
    })
}

/// One straight piece of the ridge line: heights over the core, way along the axis, lean.
struct Step {
    h: [f64; 2],
    up: f64,
    lean: [f64; 2],
}

impl Step {
    /// Way along the axis with the share `k` of the lean left.
    fn along(&self, k: f64) -> f64 {
        self.up - (self.lean[1] - self.lean[0]) * (1.0 - k)
    }
}

/// The outline alone, one body for each start; its h = 0 runs from one end to the other.
fn coil(
    profile: &Profile,
    hx: &Helix,
    t: &Turns,
    r: &Resolved,
    lod: Lod,
    name: &str,
    line: &dyn Fn(usize) -> Result<(Vec<V2>, f64, V2), FamilyError>,
) -> Result<Turned, FamilyError> {
    if hx.clear.is_some() {
        return Err(gerr(name, "clear() widens a helix with a core; draw a larger outline, or add core(radius)"));
    }
    let (p, area, mid) = line(seg_for(&[profile], r, lod.segments(), name)?)?;
    let (near, far) = p.iter().fold((f64::MAX, f64::MIN), |s, q| (s.0.min(q.x), s.1.max(q.x)));
    let (lo, hi) = p.iter().fold((f64::MAX, f64::MIN), |s, q| (s.0.min(q.y), s.1.max(q.y)));
    if near <= 1e-6 {
        return Err(gerr(name, format!(
            "the outline (r, h) starts {} from the axis, r must stay above 0; add core(radius) for ridges on a full rod",
            mm(near, false)
        )));
    }
    let lead = t.lead();
    if (t.starts > 1 || t.b - t.a >= lead) && hi - lo > t.pitch * (1.0 - 1e-6) {
        return Err(too_wide(t, hi - lo, name));
    }
    closes(t, near, t.a + lo, t.b + hi, name)?;
    let n = look::scale_segments(lod.segments(), far).max(12);
    let ridges = (t.b - t.a) / t.pitch;
    if (n * p.len()) as f64 * (ridges + t.starts as f64) > MAX_SWEPT as f64 {
        let most = (MAX_SWEPT as f64 / (n * p.len()) as f64 - t.starts as f64).floor().max(1.0);
        return Err(gerr(name, format!(
            "the helix passes {} times along its length, too many to draw (limit {MAX_SWEPT} points); a pitch of {} or a length of {} works",
            ridges.ceil(), mm((t.b - t.a) / most, true), mm(most * t.pitch, false)
        )));
    }
    let steps = ((n as f64 * (t.b - t.a) / lead).ceil() as usize).max(2);
    let mut m = Mb::default();
    let np = p.len();
    for s in 0..t.starts {
        let ring = |m: &mut Mb, k: usize| -> (Vec<V2>, Vec<u32>) {
            let z = t.a + (t.b - t.a) * k as f64 / steps as f64;
            let (th, f) = (TAU * (z - t.pitch * s as f64) / lead, t.rise(z));
            let q: Vec<V2> = p.iter().map(|q| v2(near + (q.x - near) * f - t.slope * (z + q.y), z + q.y)).collect();
            let ids = q.iter().map(|q| m.v(v3(q.x * th.cos(), q.x * th.sin(), q.y))).collect();
            (q, ids)
        };
        let shut = |m: &mut Mb, (q, ids): &(Vec<V2>, Vec<u32>), flip: bool| match m.cap_all(q, ids, flip) {
            true => Ok(()),
            false => Err(gerr(name, "the outline crosses itself")),
        };
        let mut last = ring(&mut m, 0);
        shut(&mut m, &last, false)?;
        for k in 1..=steps {
            if crate::cancel::requested() {
                return Err(gerr(name, "stopped"));
            }
            crate::cancel::charge(2 * np);
            let next = ring(&mut m, k);
            for i in 0..np {
                let j = (i + 1) % np;
                m.tris.push([last.1[i], next.1[i], next.1[j]]);
                m.tris.push([last.1[i], next.1[j], last.1[j]]);
            }
            last = next;
        }
        shut(&mut m, &last, true)?;
    }
    t.place(&mut m);
    let (d, h) = (area * (mid.x - near), area * mid.y);
    let vol = TAU / t.pitch * t.over(|z| {
        let f = t.rise(z);
        f * (near * area + f * d - t.slope * (z * area + h))
    });
    let (q, per) = (line(96)?.0, TAU / lead);
    let sides: f64 = (0..q.len())
        .map(|i| {
            let (p, d) = (q[i], q[(i + 1) % q.len()] - q[i]);
            gauss(0.0, 1.0, |k| t.over(|z| {
                let (x, y, f) = (p.x + d.x * k - near, p.y + d.y * k, t.rise(z));
                let (r, out) = ((near + x * f - t.slope * (z + y)) * per, d.x * f - t.slope * d.y);
                (r * r * (d.y * d.y + out * out) + (d.y * (x * t.grades(z).0 - t.slope) - out).powi(2)).sqrt()
            }))
        })
        .sum();
    let ends = area * (t.rise(t.a) + t.rise(t.b));
    Ok(Turned {
        m,
        vol,
        area: t.starts as f64 * (sides + ends),
        far: far - (t.slope * (t.a + lo)).min(t.slope * (t.b + hi)),
        ridged: true,
        note: None,
    })
}

#[cfg(test)]
mod tests {
    use crate::component::{Family, Lod};
    use std::rc::Rc;

    #[test]
    fn copies_share_one_body() {
        let rod = "sweep Rod poly(4mm, 0, 5mm, 0.75mm, 4mm, 1.5mm) helix(1.5mm) z(0, 30mm) core(4mm)";
        for (pattern, bodies) in [("grid(3, 3, 30mm, 30mm)", 1), ("each(i, 9) move(i * 30mm, 0, 0)", 1), ("runout(i * 1mm) each(i, 9) move(i * 30mm, 0, 0)", 9)] {
            let f = Family::parse(&format!("family Set\n{rod} {pattern}\n")).unwrap();
            let r = f.resolve(&[], &[]).unwrap();
            for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
                let made = f.copies_of(&f.solids[0], &r, lod, false).unwrap();
                assert_eq!(made.iter().map(|c| c.tfs.len()).sum::<usize>(), 9, "{pattern}");
                let mut own: Vec<_> = made.iter().map(|c| Rc::as_ptr(&c.body)).collect();
                own.dedup();
                assert_eq!(own.len(), bodies, "{pattern}");
            }
        }
    }
}
