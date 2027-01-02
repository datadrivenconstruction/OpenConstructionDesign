// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Component body construction: mesh (visible bodies at the level of detail), exact volume
//! (extrusion A·h, revolve via Pappus's theorem, transition via the prismatoid formula, sweep via the mesh
//! corrected by the exact profile area), bounding box, plan lines.

use super::expr::{Dim, Op, ANGLE, LENGTH, NUMBER};
use super::letters;
use super::look;
use super::outline;
use super::plant;
use super::edges::{self, Edges, Rule};
use super::repeat::Chain;
use super::smooth;
use super::sweep;
use super::{
    Axis, Expr, Family, FamilyError, Hosting, Pattern, Profile, Resolved, Shape, Side, SymShape, Vis, MAX_BUILT,
    MAX_PATTERN,
    COARSE, FINE, MEDIUM, MODEL, PLAN,
};
use crate::math::{v2, v3, V2, V3};
use crate::mesh::Mesh;
use crate::poly;
use std::borrow::Cow;
use std::f64::consts::TAU;
use std::rc::Rc;

#[path = "skin.rs"]
mod skin;
#[path = "helix.rs"]
mod helix;
#[path = "exact.rs"]
mod exact;
#[path = "brep_form.rs"]
mod brep_form;
#[path = "memo.rs"]
mod memo;
#[path = "motion.rs"]
mod motion;
pub use motion::{Axis3, Motion};
pub use memo::booleans_made;
pub use exact::{Exact, Frame, Outline};
pub use brep_form::{Base, BrepForm, CutTool, Cutter, Drilled};

/// Level of detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lod {
    Coarse,
    Medium,
    Fine,
}

impl Lod {
    pub fn bit(self) -> Vis {
        match self {
            Lod::Coarse => COARSE,
            Lod::Medium => MEDIUM,
            Lod::Fine => FINE,
        }
    }
    /// Segments per full turn.
    pub fn segments(self) -> usize {
        match self {
            Lod::Coarse => 12,
            Lod::Medium => 32,
            Lod::Fine => 64,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub material: String,
    /// Colour the family gives this body, 0xRRGGBB; none: the material's.
    pub color: Option<u32>,
    /// Exact body volume (for a cut, the subtracted volume).
    pub volume: f64,
    pub void: bool,
    /// Visible in 3D at this level of detail.
    pub visible: bool,
    /// Largest side of the body's bounding box, m.
    pub size: f64,
}

impl Built {
    /// `volume` split between the materials of the bodies, by what each holds after its cuts.
    /// Empty when no shown body closes a volume.
    pub fn volume_by_material(&self) -> Vec<(String, f64)> {
        let mut held = vec![0.0; self.parts.len()];
        let m = &self.mesh;
        for (t, k) in m.triangles.iter().zip(&m.face_of) {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            if let Some(h) = held.get_mut(*k as usize) {
                *h += a.x * (b.y * c.z - b.z * c.y) + a.y * (b.z * c.x - b.x * c.z) + a.z * (b.x * c.y - b.y * c.x);
            }
        }
        let mut out: Vec<(String, f64)> = vec![];
        for (p, v) in self.parts.iter().zip(held).filter(|(p, _)| !p.void) {
            let v = v.abs() / 6.0;
            match out.iter_mut().find(|o| o.0 == p.material) {
                Some(o) => o.1 += v,
                None => out.push((p.material.clone(), v)),
            }
        }
        out.retain(|o| o.1 > 0.0);
        let all: f64 = out.iter().map(|o| o.1).sum();
        // curved bodies are meshed, so the shares are scaled to the exact total
        out.iter_mut().for_each(|o| o.1 *= self.volume / all);
        out
    }
}

#[derive(Clone, Debug)]
pub struct Built {
    /// Bodies visible in 3D, voids cut out at medium and fine; `face_of` is the body index in `parts`.
    pub mesh: Mesh,
    /// Bodies minus what the voids take from them, m³; independent of visibility.
    pub volume: f64,
    /// Surface area of the bodies (from the mesh), m².
    pub surface: f64,
    /// Bounding box of the bodies in component coordinates.
    pub bbox: [V3; 2],
    pub parts: Vec<Part>,
    /// Plan lines: symbols and outlines of bodies with `plan` visibility.
    pub plan: Vec<(V2, V2)>,
    /// A helix on a core is part of it: its ridges show at the fine level.
    pub helix: bool,
    /// (body, message): what the build changed or draws simpler than the family asks.
    pub notes: Vec<(String, String)>,
    /// Bodies shown whole although a void meets them: the cut failed or passed the work cap.
    pub uncut: Vec<String>,
    /// The first triangle of `mesh` of each placed copy, ascending.
    pub starts: Vec<usize>,
}

thread_local! {
    /// Notes of the build in progress and how deep builds are nested.
    static NOTES: std::cell::RefCell<(Vec<(String, String)>, usize)> = const { std::cell::RefCell::new((vec![], 0)) };
}

fn note(solid: &str, msg: String) {
    NOTES.with(|n| {
        let v = &mut n.borrow_mut().0;
        let x = (solid.to_string(), msg);
        // an uncut body is never dropped from the list: an export refuses on it
        if !v.contains(&x) && (v.len() < 64 || x.1 == NOT_CUT) {
            v.push(x);
        }
    })
}

/// Collects the notes of one outermost build; nested builds leave theirs to it.
struct NoteScope;

impl NoteScope {
    fn open() -> NoteScope {
        NOTES.with(|n| {
            let mut n = n.borrow_mut();
            if n.1 == 0 {
                n.0.clear();
            }
            n.1 += 1;
        });
        NoteScope
    }
    fn take(&self) -> Vec<(String, String)> {
        NOTES.with(|n| {
            let mut n = n.borrow_mut();
            if n.1 == 1 { std::mem::take(&mut n.0) } else { vec![] }
        })
    }
}

impl Drop for NoteScope {
    fn drop(&mut self) {
        NOTES.with(|n| n.borrow_mut().1 -= 1);
    }
}

/// The build's notes and the "body: message" lines of its ridged bodies, as one list.
fn all_notes(mut all: Vec<(String, String)>, said: Vec<String>) -> Vec<(String, String)> {
    for s in said {
        let (body, msg) = s.split_once(": ").unwrap_or(("", &s));
        let x = (body.to_string(), msg.to_string());
        if !all.contains(&x) {
            all.push(x);
        }
    }
    all
}

/// A size cut down by less than this is a rounding detail, not worth a note.
const NOTE_FIT: f64 = 0.995;

fn mm(x: f64) -> String {
    format!("{} mm", (x * 1e4).round() / 10.0)
}

/// Sizes of `e` in metres; `len` is the body length the side edges run.
fn rule(e: &Edges, r: &Resolved, name: &str) -> Result<Rule, FamilyError> {
    let l = |x: &Expr| num(x, r, LENGTH, name);
    let a = l(&e.size[0])?;
    let b = match e.size.get(1) {
        Some(x) => l(x)?,
        None => a,
    };
    if !(a > 0.0 && b > 0.0) {
        return Err(gerr(name, format!("edge size must be above 0; use {}", edges::USAGE)));
    }
    let longer = e.longer.as_ref().map(|x| l(x)).transpose()?.unwrap_or(0.0);
    Ok(Rule { chamfer: e.chamfer, a, b, top: e.top, bottom: e.bottom, side: e.side, convex: e.convex, along: e.along, longer })
}

/// Side edges of a cornered outline rounded or cut by `ru`, the corners of the inner outline of
/// a frame too (concave ones for the material); the exact area follows. Returns how the new
/// segments follow the old edges, outline and inner outline.
fn side_corners(p: &mut Prof, ru: &Rule, seg: usize, name: &str) -> (edges::Rounded, edges::Rounded) {
    if p.circle.is_some() {
        return (edges::Rounded::plain(&p.pts), edges::Rounded::plain(&p.hole));
    }
    let convex_only = ru.convex;
    let o = edges::corners(&p.pts, ru.chamfer, ru.a, ru.b, seg, &|c| c || !convex_only);
    // a corner the inner outline turns left at is a concave edge of the material
    let h = if p.hole.is_empty() {
        edges::Rounded::plain(&p.hole)
    } else {
        edges::corners(&p.hole, ru.chamfer, ru.a, ru.b, seg, &|c| !c || !convex_only)
    };
    let fit = o.fit.min(h.fit);
    if fit < NOTE_FIT {
        note(name, format!("edge {} cut to {} to fit the outline", mm(ru.a), mm(ru.a * fit)));
    }
    p.area += o.da - h.da;
    p.pts = o.pts.clone();
    p.hole = h.pts.clone();
    p.centroid = poly::centroid(&p.pts);
    (o, h)
}

/// Profiles whose outlines have real corners: the ones `edges(..)` rounds along the body.
fn cornered(p: &Profile) -> bool {
    matches!(p, Profile::Rect(_) | Profile::Poly(_) | Profile::Frame(_))
}

/// End cap between an outline and its inner outline; vertex by vertex when the counts match,
/// else triangulated with the hole.
fn ring_cap(m: &mut Mb, pts: &[V2], ring: &[u32], hole_pts: &[V2], hole: &[u32], flip: bool) {
    if ring.len() == hole.len() {
        annulus(m, ring, hole, flip);
        return;
    }
    let rev: Vec<V2> = hole_pts.iter().rev().copied().collect();
    let ids: Vec<u32> = ring.iter().copied().chain(hole.iter().rev().copied()).collect();
    for t in crate::gsolid::cap(pts, &[rev]) {
        let [a, b, c] = t.map(|i| ids[i]);
        if flip {
            m.t(a, c, b);
        } else {
            m.t(a, b, c);
        }
    }
}

/// An extrusion along z from `z[0]` to `z[1]` with the edges `ru` takes rounded or cut: side
/// edges on the outline as in `edges(..)`, end edges as a loft of one section. Outlines run
/// counter-clockwise, `hole` empty when there is none; `smooth` marks a ring without corners.
/// Gives closed triangles and the share of the size that fits (1: all of it); `None` when the
/// rule takes no edge of this body.
#[allow(clippy::type_complexity)]
pub(crate) fn edged_prism(
    outer: &[V2],
    hole: &[V2],
    smooth: [bool; 2],
    z: [f64; 2],
    ru: &Rule,
    seg: usize,
) -> Result<Option<(Vec<V3>, Vec<[u32; 3]>, f64)>, String> {
    let side = ru.sides(Some(Axis::Z), z[1] - z[0]);
    let corner = |p: &[V2], round: bool| {
        if side && !round && !p.is_empty() {
            edges::corners(p, ru.chamfer, ru.a, ru.b, seg, &|_| true)
        } else {
            edges::Rounded::plain(p)
        }
    };
    let (o, h) = (corner(outer, smooth[0]), corner(hole, smooth[1]));
    let cut = |r: &edges::Rounded, src: &[V2]| r.pts.len() != src.len();
    let sides_cut = cut(&o, outer) || cut(&h, hole);
    let on = [ru.bottom, ru.top].map(|e| e && ru.along != Some(Axis::Z));
    let weights = |r: &edges::Rounded, src: &[V2], round: bool, on: bool| {
        if on {
            r.carry(&ru.end_edges(src, Axis::Z, round))
        } else {
            vec![0.0; r.pts.len()]
        }
    };
    // with no direction every edge of a taken end is whole: the outline is then inset, which lets
    // the facets of a rounded corner close up
    let (w, hw) = if ru.along.is_none() {
        ([vec![], vec![]], [vec![], vec![]])
    } else {
        (
            [0, 1].map(|k| weights(&o, outer, smooth[0], on[k])),
            [0, 1].map(|k| weights(&h, hole, smooth[1], on[k])),
        )
    };
    let taken = [0, 1].map(|k| on[k] && (ru.along.is_none() || w[k].iter().chain(&hw[k]).any(|x| *x > 0.0)));
    if !sides_cut && taken == [false, false] {
        return Ok(None);
    }
    let down = if ru.chamfer { ru.b } else { ru.a };
    let mut loft = smooth::Loft {
        sections: vec![o.pts.clone(), o.pts.clone()],
        holes: if h.pts.is_empty() { vec![] } else { vec![h.pts.clone(), h.pts.clone()] },
        z: z.to_vec(),
        round: taken.map(|t| if t { down } else { 0.0 }),
        chamfer: ru.chamfer,
        run: if ru.chamfer { ru.a / ru.b } else { 1.0 },
        weights: w,
        hole_weights: hw,
        shell: None,
        floor: 0.0,
        strict: true,
    };
    let (rings, end_fit) = loft.rings_fitted(seg)?;
    let mut m = Mb::default();
    let place = |m: &mut Mb, z: f64, p: &[V2]| -> Vec<u32> { p.iter().map(|q| m.v(v3(q.x, q.y, z))).collect() };
    let ids: Vec<Vec<u32>> = rings.iter().map(|(z, o, _)| place(&mut m, *z, o)).collect();
    let hids: Vec<Vec<u32>> = rings.iter().map(|(z, _, h)| place(&mut m, *z, h)).collect();
    let last = ids.len() - 1;
    for (k, flip) in [(0, true), (last, false)] {
        // points closed up by the inset count once
        let distinct = |p: &[V2], ids: &[u32]| -> (Vec<V2>, Vec<u32>) {
            let n = p.len();
            (0..n).filter(|&i| (p[i] - p[(i + n - 1) % n]).len() > 1e-9).map(|i| (p[i], ids[i])).unzip()
        };
        let (op, mut ring) = distinct(&rings[k].1, &ids[k]);
        let mut inner = vec![];
        if !rings[k].2.is_empty() {
            let (mut hp, mut hi) = distinct(&rings[k].2, &hids[k]);
            hp.reverse();
            hi.reverse();
            ring.extend(hi);
            inner.push(hp);
        }
        for t in crate::gsolid::cap(&op, &inner) {
            let [a, b, c] = t.map(|i| ring[i]);
            if flip {
                m.t(a, c, b);
            } else {
                m.t(a, b, c);
            }
        }
    }
    for k in 0..last {
        sides(&mut m, &ids[k], &ids[k + 1]);
        if !loft.holes.is_empty() {
            sides(&mut m, &hids[k + 1], &hids[k]);
        }
    }
    let (pos, tris) = merged(&m.pos, &m.tris);
    // an opening that comes to touch the outline leaves no body between them
    let met = rings.iter().any(|(_, o, h)| meet(o, h));
    Ok(Some((pos, tris, if met { 0.0 } else { o.fit.min(h.fit).min(end_fit) })))
}

/// Whether two closed outlines cross or come within 0.1 um of each other.
fn meet(a: &[V2], b: &[V2]) -> bool {
    let near = |p: V2, s: V2, t: V2| {
        let d = t - s;
        let u = if d.len() > 0.0 { ((p - s).dot(d) / d.dot(d)).clamp(0.0, 1.0) } else { 0.0 };
        (p - v2(s.x + d.x * u, s.y + d.y * u)).len() < 1e-7
    };
    // edges of both rings by their left end: only pairs whose x ranges overlap are compared
    let mut edges: Vec<(f64, f64, V2, V2, bool)> = [(a, false), (b, true)]
        .into_iter()
        .flat_map(|(p, second)| {
            (0..p.len()).map(move |i| {
                let (s, t) = (p[i], p[(i + 1) % p.len()]);
                (s.x.min(t.x) - 1e-7, s.x.max(t.x) + 1e-7, s, t, second)
            })
        })
        .collect();
    edges.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut open: [Vec<(f64, f64, V2, V2, bool)>; 2] = [vec![], vec![]];
    edges.into_iter().any(|e| {
        let (lo, _, s, t, second) = e;
        // a cancelled build is not a fit
        if crate::cancel::requested() {
            return true;
        }
        let other = &mut open[usize::from(!second)];
        other.retain(|o| o.1 >= lo);
        let hit = other.iter().any(|&(.., u, v, _)| {
            let across = cross(s, t, u) * cross(s, t, v) < 0.0 && cross(u, v, s) * cross(u, v, t) < 0.0;
            across || near(s, u, v) || near(u, s, t)
        });
        open[usize::from(second)].push(e);
        hit
    })
}

/// Points the inset closed up become one vertex, so the body is closed by index; triangles left
/// with a repeated corner go.
fn merged(pos: &[V3], tris: &[[u32; 3]]) -> (Vec<V3>, Vec<[u32; 3]>) {
    // a grid of 10 nm, looked up with its neighbours so a pair across a cell edge still meets
    let mut cells: std::collections::HashMap<[i64; 3], u32> = std::collections::HashMap::new();
    let mut out: Vec<V3> = vec![];
    let map: Vec<u32> = pos
        .iter()
        .map(|p| {
            let c = [p.x, p.y, p.z].map(|v| (v * 1e8).floor() as i64);
            let near = (0..27).find_map(|k| {
                let n = [c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1];
                cells.get(&n).copied().filter(|&i| (out[i as usize] - *p).len() < 1e-8)
            });
            near.unwrap_or_else(|| {
                out.push(*p);
                cells.insert(c, out.len() as u32 - 1);
                out.len() as u32 - 1
            })
        })
        .collect();
    let tris = tris
        .iter()
        .map(|t| t.map(|i| map[i as usize]))
        .filter(|[a, b, c]| a != b && b != c && c != a)
        .collect();
    (out, tris)
}

pub(super) fn gerr(solid: &str, msg: impl Into<String>) -> FamilyError {
    FamilyError::Geometry {
        solid: solid.into(),
        msg: msg.into(),
    }
}

pub(super) fn num(e: &Expr, r: &Resolved, d: Dim, what: &str) -> Result<f64, FamilyError> {
    let v = e
        .eval(&|s| r.nums.get(s).copied())
        .map_err(|m| gerr(what, m))?;
    if !super::expr::zero_fits(v, d) {
        return Err(gerr(what, format!("expected {d}, got {}", v.d)));
    }
    Ok(v.v)
}

/// Most points of a sweep: along the path times round the outline.
const MAX_SWEPT: usize = 150_000;

struct Prof {
    pts: Vec<V2>,
    area: f64,
    centroid: V2,
    /// (center, radius) for a circle.
    circle: Option<(V2, f64)>,
    /// Inner outline of a hollow profile (ring, frame), counter-clockwise, one point for each
    /// point of `pts`; empty for a solid one.
    hole: Vec<V2>,
}

fn cross(a: V2, b: V2, c: V2) -> f64 {
    (b - a).cross(c - a)
}

/// Where two edges of an outline cross, in words; empty when none cross properly.
fn crossing(p: &[V2]) -> String {
    let n = p.len();
    for i in 0..n {
        let (a, b) = (p[i], p[(i + 1) % n]);
        for j in i + 2..n {
            let (c, d) = (p[j], p[(j + 1) % n]);
            let (d1, d2) = (cross(a, b, c), cross(a, b, d));
            if (i != 0 || j != n - 1) && d1 * d2 < 0.0 && cross(c, d, a) * cross(c, d, b) < 0.0 {
                let at = c + (d - c) * (d1 / (d1 - d2));
                return format!(" near ({}, {}) m", smooth::short(at.x), smooth::short(at.y));
            }
        }
    }
    String::new()
}

pub(super) fn simple(p: &[V2]) -> bool {
    let n = p.len();
    for i in 0..n {
        let (a, b) = (p[i], p[(i + 1) % n]);
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (c, d) = (p[j], p[(j + 1) % n]);
            let (d1, d2) = (cross(a, b, c), cross(a, b, d));
            let (d3, d4) = (cross(c, d, a), cross(c, d, b));
            if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
                return false;
            }
        }
    }
    true
}

fn prof(p: &Profile, r: &Resolved, n: usize, what: &str) -> Result<Prof, FamilyError> {
    let name = match p {
        Profile::Rect(_) => "rect",
        Profile::Circle(_) => "circle",
        Profile::Ring(_) => "ring",
        Profile::Frame(_) => "frame",
        Profile::Curve(c, _) => {
            return outline_of(p, r, n, what).map_err(|e| written(e, c.usage()));
        }
        _ => return outline_of(p, r, n, what),
    };
    outline_of(p, r, n, what).map_err(|e| written(e, super::signature(name).unwrap_or(name)))
}

/// A refused outline says how it is written, so a value in the wrong place is seen.
fn written(e: FamilyError, how: &str) -> FamilyError {
    match e {
        FamilyError::Geometry { solid, msg } => FamilyError::Geometry { solid, msg: format!("{msg}; write {how}") },
        e => e,
    }
}

fn outline_of(p: &Profile, r: &Resolved, n: usize, what: &str) -> Result<Prof, FamilyError> {
    let l = |e: &Expr| num(e, r, LENGTH, what);
    match p {
        Profile::Rect(a) => {
            let (x0, y0, x1, y1) = (l(&a[0])?, l(&a[1])?, l(&a[2])?, l(&a[3])?);
            let (xa, xb, ya, yb) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
            if xb - xa <= 1e-9 || yb - ya <= 1e-9 {
                return Err(gerr(what, "rectangle has no area"));
            }
            Ok(Prof {
                pts: vec![v2(xa, ya), v2(xb, ya), v2(xb, yb), v2(xa, yb)],
                area: (xb - xa) * (yb - ya),
                centroid: v2((xa + xb) / 2.0, (ya + yb) / 2.0),
                circle: None,
                hole: vec![],
            })
        }
        Profile::Circle(a) => {
            let (c, rad) = (v2(l(&a[0])?, l(&a[1])?), l(&a[2])?);
            if rad <= 1e-9 {
                return Err(gerr(what, "circle radius must be positive"));
            }
            let pts = (0..n)
                .map(|k| {
                    let t = TAU * k as f64 / n as f64;
                    v2(c.x + rad * t.cos(), c.y + rad * t.sin())
                })
                .collect();
            Ok(Prof {
                pts,
                area: std::f64::consts::PI * rad * rad,
                centroid: c,
                circle: Some((c, rad)),
                hole: vec![],
            })
        }
        Profile::Poly(v) => {
            let mut pts = vec![];
            for q in v {
                pts.push(v2(l(&q[0])?, l(&q[1])?));
            }
            pts.dedup_by(|a, b| (*a - *b).len() < 1e-12);
            if pts.len() > 2 && (pts[0] - pts[pts.len() - 1]).len() < 1e-12 {
                pts.pop();
            }
            // Crossing first: a bow tie has zero signed area but is a crossing, not a flat outline.
            if pts.len() >= 3 && !simple(&pts) {
                return Err(gerr(what, format!("profile crosses itself{}: list its points in order round the outline", crossing(&pts))));
            }
            let a = poly::area(&pts);
            if pts.len() < 3 || a.abs() < 1e-12 {
                return Err(gerr(what, "profile has no area: its points lie on one line, or fewer than three differ"));
            }
            if a < 0.0 {
                pts.reverse();
            }
            let centroid = poly::centroid(&pts);
            Ok(Prof {
                pts,
                area: a.abs(),
                centroid,
                circle: None,
                hole: vec![],
            })
        }
        Profile::Line(items) => {
            let at = |n: usize| -> Result<(Vec<V2>, f64, V2), FamilyError> {
                let t = outline::track(items, r, n, true, what)?;
                let pts: Vec<V2> = t.pts.iter().map(|p| v2(p.x, p.y)).collect();
                let chords = poly::area(&pts);
                let a = chords + t.beyond;
                let c = if a.abs() < 1e-15 { v2(0.0, 0.0) } else { (poly::centroid(&pts) * chords + t.moment) * (1.0 / a) };
                Ok((pts, a, c))
            };
            let (mut pts, _, _) = at(n)?;
            if pts.len() >= 3 && !simple(&pts) {
                return Err(gerr(what, format!("profile crosses itself{}: list its points in order round the outline", crossing(&pts))));
            }
            // the same area at every level of detail
            let (_, a, centroid) = at(96)?;
            if pts.len() < 3 || a.abs() < 1e-12 {
                return Err(gerr(what, "profile has no area: its points lie on one line, or fewer than three differ"));
            }
            if a < 0.0 {
                pts.reverse();
            }
            Ok(Prof { pts, area: a.abs(), centroid, circle: None, hole: vec![] })
        }
        Profile::Curve(c, v) => {
            let k = v.len() - 1;
            let vals = v
                .iter()
                .enumerate()
                .map(|(i, e)| if i == k && c.last_is_number() { num(e, r, NUMBER, what) } else { l(e) })
                .collect::<Result<Vec<f64>, _>>()?;
            let pts = c.points(&vals, n).map_err(|m| gerr(what, m))?;
            // the area does not depend on the level of detail
            let fine = c.points(&vals, 1024).map_err(|m| gerr(what, m))?;
            Ok(Prof { pts, area: poly::area(&fine), centroid: poly::centroid(&fine), circle: None, hole: vec![] })
        }
        Profile::Ring(a) => {
            let (c, ro, ri) = (v2(l(&a[0])?, l(&a[1])?), l(&a[2])?, l(&a[3])?);
            if ri.is_nan() || ro.is_nan() || ri <= 1e-9 || ro <= ri + 1e-9 {
                return Err(gerr(what, {
                    let fix = if ro > 1e-9 { format!("give an inner r above 0 and below {} m", smooth::short(ro)) } else { "the outer r must be above 0".into() };
                    format!("ring needs outer r above inner r above 0, got {} and {} m: {fix}", smooth::short(ro), smooth::short(ri))
                }));
            }
            let at = |rad: f64| -> Vec<V2> {
                (0..n)
                    .map(|k| {
                        let t = TAU * k as f64 / n as f64;
                        v2(c.x + rad * t.cos(), c.y + rad * t.sin())
                    })
                    .collect()
            };
            let area = std::f64::consts::PI * (ro * ro - ri * ri);
            Ok(Prof { pts: at(ro), area, centroid: c, circle: None, hole: at(ri) })
        }
        Profile::Letters(_) => Err(gerr(what, "letters stand on an extrude alone, without round, chamfer or shell")),
        Profile::Frame(a) => {
            let (x0, y0, x1, y1, t) = (l(&a[0])?, l(&a[1])?, l(&a[2])?, l(&a[3])?, l(&a[4])?);
            let (xa, xb, ya, yb) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
            if t.is_nan() || t <= 1e-9 || 2.0 * t >= (xb - xa).min(yb - ya) - 1e-9 {
                return Err(gerr(what, {
                    let half = smooth::short((xb - xa).min(yb - ya) / 2.0);
                    let fix = if half > 0.0 { format!("give it above 0 and below {half} m, half the narrower side") } else { "the frame has no area".into() };
                    format!("frame wall {} must be above 0 and leave an opening: {fix}", smooth::short(t))
                }));
            }
            let quad = |d: f64| vec![v2(xa + d, ya + d), v2(xb - d, ya + d), v2(xb - d, yb - d), v2(xa + d, yb - d)];
            let area = (xb - xa) * (yb - ya) - (xb - xa - 2.0 * t) * (yb - ya - 2.0 * t);
            Ok(Prof { pts: quad(0.0), area, centroid: v2((xa + xb) / 2.0, (ya + yb) / 2.0), circle: None, hole: quad(t) })
        }
    }
}

/// Segments per turn for the round outlines among `ps`: the level's count, scaled by the largest
/// radius so a tank is smooth and a pin is cheap. All outlines of one body share the count.
fn seg_for(ps: &[&Profile], r: &Resolved, base: usize, what: &str) -> Result<usize, FamilyError> {
    let mut rad: Option<f64> = None;
    for p in ps.iter().filter(|p| matches!(p, Profile::Circle(_) | Profile::Curve(..))) {
        let q = prof(p, r, base, what)?;
        let far = q.pts.iter().map(|x| (*x - q.centroid).len()).fold(0.0, f64::max);
        rad = Some(rad.map_or(far, |o| o.max(far)));
    }
    Ok(rad.map_or(base, |x| look::facets(base, x, r.sag)))
}

/// Placement of one pattern copy: turn by the rotation `m` (rows) about the origin, then move by `t`.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Tf {
    m: [[f64; 3]; 3],
    t: V3,
}

impl Tf {
    const ID: Tf = Tf { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: V3 { x: 0.0, y: 0.0, z: 0.0 } };
    fn moved(t: V3) -> Tf {
        Tf { t, ..Tf::ID }
    }
    /// Counter-clockwise turn by `th` about the axis `ax` through `c`: for x the turn is in the
    /// (y, z) plane, for y in the (x, z) plane, as the profile of an extrusion along that axis.
    pub(super) fn turned(ax: Axis, th: f64, c: V3) -> Tf {
        let (s, k) = th.sin_cos();
        let m = match ax {
            Axis::Z => [[k, -s, 0.0], [s, k, 0.0], [0.0, 0.0, 1.0]],
            Axis::X => [[1.0, 0.0, 0.0], [0.0, k, -s], [0.0, s, k]],
            Axis::Y => [[k, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, k]],
        };
        let r = Tf { m, t: v3(0.0, 0.0, 0.0) };
        Tf { m, t: c - r.p3(c) }
    }
    /// Turned by `rot` about z, then moved to `at`.
    pub(super) fn stood(at: [f64; 3], rot: f64) -> Tf {
        let t = Tf::turned(Axis::Z, rot, v3(0.0, 0.0, 0.0));
        Tf { m: t.m, t: v3(at[0], at[1], at[2]) }
    }
    /// The image across the plane at `at` on the axis `ax`.
    fn image(ax: Axis, at: f64) -> Tf {
        let mut tf = Tf::ID;
        match ax {
            Axis::X => (tf.m[0][0], tf.t.x) = (-1.0, 2.0 * at),
            Axis::Y => (tf.m[1][1], tf.t.y) = (-1.0, 2.0 * at),
            Axis::Z => (tf.m[2][2], tf.t.z) = (-1.0, 2.0 * at),
        }
        tf
    }
    pub(super) fn is_id(&self) -> bool {
        *self == Tf::ID
    }
    /// The copy is an image: its triangles must be turned over to keep facing out.
    pub(super) fn mirrored(&self) -> bool {
        let [a, b, c] = self.m.map(|r| v3(r[0], r[1], r[2]));
        a.cross(b).dot(c) < 0.0
    }
    /// The placement that takes a copy back: every one is a turn or an image, so its transpose.
    fn back(&self) -> Tf {
        let mut m = [[0.0; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, x) in row.iter_mut().enumerate() {
                *x = self.m[j][i];
            }
        }
        let turn = Tf { m, t: v3(0.0, 0.0, 0.0) };
        Tf { m, t: turn.p3(self.t) * -1.0 }
    }
    /// Position and turn about z, when that is all it is.
    pub(super) fn in_plan(&self) -> Option<([f64; 3], f64)> {
        let m = &self.m;
        let flat = [m[2][0], m[2][1], m[0][2], m[1][2], m[2][2] - 1.0].iter().all(|x| x.abs() < 1e-9);
        (flat && !self.mirrored()).then(|| ([self.t.x, self.t.y, self.t.z], m[1][0].atan2(m[0][0])))
    }
    /// The copy stays upright (or exactly upside down): plan outlines can be turned with it.
    fn upright(&self) -> bool {
        self.m[2][0] == 0.0 && self.m[2][1] == 0.0 && self.m[2][2].abs() == 1.0 && self.m[0][2] == 0.0 && self.m[1][2] == 0.0
    }
    fn p2(&self, p: V2) -> V2 {
        let q = self.p3(v3(p.x, p.y, 0.0));
        v2(q.x, q.y)
    }
    pub(super) fn p3(&self, p: V3) -> V3 {
        let m = &self.m;
        v3(
            m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z + self.t.x,
            m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z + self.t.y,
            m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z + self.t.z,
        )
    }
    /// `self` after `a`.
    pub(super) fn after(&self, a: &Tf) -> Tf {
        let mut m = [[0.0; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, x) in row.iter_mut().enumerate() {
                *x = (0..3).map(|k| self.m[i][k] * a.m[k][j]).sum();
            }
        }
        Tf { m, t: self.p3(a.t) }
    }
}

/// Centre of a turn in 3D from its two profile coordinates.
fn centre(ax: Axis, c1: f64, c2: f64) -> V3 {
    match ax {
        Axis::Z => v3(c1, c2, 0.0),
        Axis::X => v3(0.0, c1, c2),
        Axis::Y => v3(c1, 0.0, c2),
    }
}

/// Copies of a solid's pattern clauses (one identity placement without any).
pub(super) fn placements<'p>(pat: impl Iterator<Item = &'p Pattern>, r: &Resolved, name: &str) -> Result<Vec<Tf>, FamilyError> {
    let count = |e: &Expr| -> Result<usize, FamilyError> {
        let n = num(e, r, NUMBER, name)?;
        if !n.is_finite() || n < 0.5 || (n - n.round()).abs() > 1e-6 || n.round() as usize > MAX_PATTERN {
            return Err(gerr(name, format!("pattern count must be a whole number from 1 to {MAX_PATTERN}, got {n}")));
        }
        Ok(n.round() as usize)
    };
    let l = |e: &Expr| num(e, r, LENGTH, name);
    let mut out = vec![Tf::ID];
    for p in pat {
        let a = p.exprs();
        let step: Vec<Tf> = match p {
            Pattern::Array(_) => {
                let d = v3(l(&a[1])?, l(&a[2])?, l(&a[3])?);
                (0..count(&a[0])?).map(|k| Tf::moved(d * k as f64)).collect()
            }
            Pattern::Grid(_) => {
                let (nx, ny, dx, dy) = (count(&a[0])?, count(&a[1])?, l(&a[2])?, l(&a[3])?);
                (0..ny)
                    .flat_map(|j| (0..nx).map(move |i| Tf::moved(v3(dx * i as f64, dy * j as f64, 0.0))))
                    .collect()
            }
            Pattern::Polar(_, ax) => {
                let (n, c) = (count(&a[0])?, centre(*ax, l(&a[1])?, l(&a[2])?));
                let sweep = num(&a[3], r, ANGLE, name)?;
                let d = if sweep.abs() >= TAU - 1e-9 { sweep / n as f64 } else { sweep / (n.max(2) - 1) as f64 };
                (0..n).map(|k| Tf::turned(*ax, d * k as f64, c)).collect()
            }
            Pattern::Along(_, path) => spread(count(&a[0])?, &outline::track(path, r, 360, false, name)?.pts, name)?,
            Pattern::Turn(_, ax) => {
                let (th, c) = (num(&a[0], r, ANGLE, name)?, centre(*ax, l(&a[1])?, l(&a[2])?));
                vec![Tf::turned(*ax, th, c)]
            }
            Pattern::Move(_) => vec![Tf::moved(v3(l(&a[0])?, l(&a[1])?, l(&a[2])?))],
            Pattern::Mirror(_, ax, keep) => {
                let image = Tf::image(*ax, l(&a[0])?);
                if *keep { vec![Tf::ID, image] } else { vec![image] }
            }
        };
        out = out.iter().flat_map(|a| step.iter().map(move |s| s.after(a))).collect();
        if out.len() > MAX_PATTERN {
            return Err(gerr(name, format!("pattern makes {} copies, limit {MAX_PATTERN}", out.len())));
        }
    }
    Ok(out)
}

/// `n` places evenly over the length of a line, ends included (a closed line has no end), each
/// turned in plan so that its x looks along the line.
fn spread(n: usize, pts: &[V3], name: &str) -> Result<Vec<Tf>, FamilyError> {
    let mut run = vec![0.0];
    pts.windows(2).for_each(|w| run.push(run[run.len() - 1] + (w[1] - w[0]).len()));
    let total = run[run.len() - 1];
    if pts.len() < 2 || total < 1e-9 {
        return Err(gerr(name, "along: the path has no length"));
    }
    let closed = (pts[pts.len() - 1] - pts[0]).len() < 1e-9;
    let step = total / if closed { n } else { (n - 1).max(1) } as f64;
    let last = pts.len() - 2;
    let dir = |k: usize| (pts[k + 1] - pts[k]).normalized();
    let mut yaw = 0.0;
    let mut k = 0;
    Ok((0..n)
        .map(|i| {
            let at = (step * i as f64).min(total);
            while k < last && run[k + 1] <= at - 1e-9 {
                k += 1;
            }
            let t = ((at - run[k]) / (run[k + 1] - run[k]).max(1e-12)).clamp(0.0, 1.0);
            let next = match k < last {
                true => Some(k + 1),
                false => closed.then_some(0),
            };
            let d = match next {
                Some(j) if t > 1.0 - 1e-9 => dir(k) + dir(j),
                _ if closed && at < 1e-9 => dir(last) + dir(0),
                _ => dir(k),
            };
            // straight up the copy keeps the way it faced
            if d.x.hypot(d.y) > 1e-6 {
                yaw = d.y.atan2(d.x);
            }
            let p = pts[k] + (pts[k + 1] - pts[k]) * t;
            Tf::stood([p.x, p.y, p.z], yaw)
        })
        .collect())
}

fn placed(m: &Mb, outline: &[(V2, V2)], tf: &Tf) -> (Mb, Vec<(V2, V2)>) {
    let mut body = Mb { pos: m.pos.iter().map(|p| tf.p3(*p)).collect(), tris: m.tris.clone() };
    if tf.mirrored() {
        body.flip();
    }
    if tf.upright() {
        return (body, outline.iter().map(|(a, b)| (tf.p2(*a), tf.p2(*b))).collect());
    }
    // a copy tilted about x or y: its plan is the box of the turned body
    let mut plan = vec![];
    if !outline.is_empty() {
        bbox_rect(&body, &mut plan);
    }
    (body, plan)
}

/// One body of a solid and the places it stands in.
struct Copies<'r> {
    env: Cow<'r, Resolved>,
    body: Rc<(Mb, f64, Vec<(V2, V2)>)>,
    /// Exact area of a helix.
    skin: Option<f64>,
    /// The plain body of a void drawn with its ridges, for a cut that is too much with them.
    bare: Option<Rc<Mb>>,
    /// A helix drawn without its ridges.
    plain: bool,
    note: Option<String>,
    tfs: Vec<Tf>,
}

fn helix_of(s: &Shape) -> Option<(&Profile, &super::sweep::Helix)> {
    match s {
        Shape::Sweep { profile, vary, .. } => vary.helix.as_deref().map(|h| (profile, h)),
        _ => None,
    }
}

/// A helical sweep and its plan; `plain`: without its ridges.
fn turned(
    (profile, hx): (&Profile, &super::sweep::Helix),
    r: &Resolved,
    lod: Lod,
    plain: bool,
    name: &str,
) -> Result<(helix::Turned, Vec<(V2, V2)>), FamilyError> {
    let x = helix::body(profile, hx, r, lod, plain, name)?;
    let mut plan = vec![];
    if hx.dir == Axis::Z {
        let c = v2(num(&hx.axis[0], r, LENGTH, name)?, num(&hx.axis[1], r, LENGTH, name)?);
        let n = lod.segments();
        let ring: Vec<V2> = (0..n).map(|k| TAU * k as f64 / n as f64).map(|a| c + v2(a.cos(), a.sin()) * x.far).collect();
        ring_edges(&ring, &mut plan);
    } else {
        bbox_rect(&x.m, &mut plan);
    }
    Ok((x, plan))
}

/// Lines of a symbol that turns, mirrors or repeats.
fn symbol_copies(s: &SymShape, chain: &Chain, r: &Resolved, lod: Lod) -> Result<Vec<(V2, V2)>, FamilyError> {
    let mut out = vec![];
    for env in chain.copies(r).map_err(|m| gerr("symbol", m))? {
        let mut one = vec![];
        symbol_lines(s, &env, lod, &mut one)?;
        for tf in placements(chain.patterns(), &env, "symbol")? {
            out.extend(one.iter().map(|(a, b)| (tf.p2(*a), tf.p2(*b))));
        }
    }
    Ok(out)
}

#[path = "curved.rs"]
pub(super) mod curved;

/// Mesh accumulator for a single body.
#[derive(Default)]
struct Mb {
    pos: Vec<V3>,
    tris: Vec<[u32; 3]>,
}

impl Mb {
    fn v(&mut self, p: V3) -> u32 {
        self.pos.push(p);
        self.pos.len() as u32 - 1
    }
    fn t(&mut self, a: u32, b: u32, c: u32) {
        let (pa, pb, pc) = (
            self.pos[a as usize],
            self.pos[b as usize],
            self.pos[c as usize],
        );
        if (pb - pa).cross(pc - pa).len() > 1e-18 {
            self.tris.push([a, b, c]);
        }
    }
    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.t(a, b, c);
        self.t(a, c, d);
    }
    /// Cap over the profile: `ring` holds vertex indices in profile order (counter-clockwise).
    fn cap(&mut self, pts: &[V2], ring: &[u32], flip: bool) {
        for t in poly::triangulate(pts) {
            let [a, b, c] = t.map(|i| ring[i]);
            if flip {
                self.t(a, c, b);
            } else {
                self.t(a, b, c);
            }
        }
    }
    /// Cap of an outline with points on its straight sides: each of them stays a corner of the cap,
    /// so it closes with the side faces.
    fn cap_all(&mut self, pts: &[V2], ring: &[u32], flip: bool) -> bool {
        let (n, k) = (pts.len(), 1.0 / pts.len() as f64);
        let c = pts.iter().fold(v2(0.0, 0.0), |s, p| s + *p) * k;
        if (0..n).all(|i| (pts[i] - c).cross(pts[(i + 1) % n] - c) > 1e-12) {
            let mid = ring.iter().fold(v3(0.0, 0.0, 0.0), |s, i| s + self.pos[*i as usize]) * k;
            self.pos.push(mid);
            let m = self.pos.len() as u32 - 1;
            let mut put = |a: u32, b: u32, c: u32| self.tris.push(if flip { [a, c, b] } else { [a, b, c] });
            (0..n).for_each(|i| put(ring[i], ring[(i + 1) % n], m));
            return true;
        }
        let Some(tris) = crate::mesh_ops::triangulate_region(pts, &[]) else { return false };
        for t in tris {
            let [a, b, c] = t.map(|i| ring[i]);
            self.tris.push(if flip { [a, c, b] } else { [a, b, c] });
        }
        true
    }
    /// Cap of an outline whose corners may have closed to one point.
    fn cap_distinct(&mut self, pts: &[V2], ring: &[u32], flip: bool) {
        let n = pts.len();
        let keep: Vec<usize> = (0..n).filter(|&k| (pts[k] - pts[(k + n - 1) % n]).len() > 1e-9).collect();
        if keep.len() == n {
            return self.cap(pts, ring, flip);
        }
        let (p, r): (Vec<V2>, Vec<u32>) = keep.iter().map(|&k| (pts[k], ring[k])).unzip();
        self.cap(&p, &r, flip);
    }
    fn flip(&mut self) {
        for t in &mut self.tris {
            t.swap(1, 2);
        }
    }
    fn volume(&self) -> f64 {
        self.tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| self.pos[i as usize]);
                a.dot(b.cross(c))
            })
            .sum::<f64>()
            / 6.0
    }
    fn area(&self) -> f64 {
        self.tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| self.pos[i as usize]);
                (b - a).cross(c - a).len() * 0.5
            })
            .sum()
    }
}

const HOLLOW_ONLY: &str = "ring and frame outlines extrude, revolve, sweep or loft; a sweep with two of them along a straight path joins them; for a blend use a solid outline and a void, or shell";

/// Cap between an outline and its inner outline, vertex by vertex (both counter-clockwise in
/// the profile plane); `flip` turns it to face the other way, as `Mb::cap`.
fn annulus(m: &mut Mb, outer: &[u32], inner: &[u32], flip: bool) {
    let n = outer.len().min(inner.len());
    for k in 0..n {
        let j = (k + 1) % n;
        if flip {
            m.t(outer[k], inner[j], outer[j]);
            m.t(outer[k], inner[k], inner[j]);
        } else {
            m.t(outer[k], outer[j], inner[j]);
            m.t(outer[k], inner[j], inner[k]);
        }
    }
}

/// Mesh, volume and plan lines of raised lettering.
fn raised(t: &letters::Letters, dir: Axis, range: &[Expr; 2], r: &Resolved, lod: Lod, name: &str) -> Result<(Mb, f64, Vec<(V2, V2)>), FamilyError> {
    let l = |e: &Expr| num(e, r, LENGTH, name);
    let mut m = Mb::default();
    let mut plan = vec![];
    let say = t.text(r).map_err(|m| gerr(name, m))?;
    let (c, h) = (v2(l(&t.at[0])?, l(&t.at[1])?), l(&t.height)?);
    let w = t.width.as_ref().map(|e| l(e)).transpose()?;
    let (a, b) = (l(&range[0])?, l(&range[1])?);
    let depth = (b - a).abs();
    if depth <= 1e-9 {
        return Err(gerr(name, "extrusion has no depth"));
    }
    // seen from the side of `b`, up is the second axis and the first runs to the right
    let back = (dir == Axis::Y) != (b < a);
    let (a, b) = (a.min(b), a.max(b));
    let map = |q: V2, w: f64| match dir {
        Axis::Z => v3(q.x, q.y, w),
        Axis::X => v3(w, q.x, q.y),
        Axis::Y => v3(q.x, w, q.y),
    };
    let at = |steps: usize| letters::regions(&say, h, w, steps).map_err(|m| gerr(name, m));
    for (outer, holes) in at((lod.segments() / 12).clamp(1, 6))? {
        let put = |l: Vec<V2>| -> Vec<V2> {
            let mut l: Vec<V2> = l.into_iter().map(|p| c + v2(if back { -p.x } else { p.x }, p.y)).collect();
            if back {
                l.reverse();
            }
            l
        };
        let (outer, holes) = (put(outer), holes.into_iter().map(put).collect::<Vec<_>>());
        let tris = crate::mesh_ops::triangulate_region(&outer, &holes)
            .ok_or_else(|| gerr(name, format!("the letters of \"{say}\" do not close at this size")))?;
        let (mut lo, mut hi) = (vec![], vec![]);
        for ring in std::iter::once(&outer).chain(&holes) {
            let x: Vec<u32> = ring.iter().map(|q| m.v(map(*q, a))).collect();
            let y: Vec<u32> = ring.iter().map(|q| m.v(map(*q, b))).collect();
            sides(&mut m, &x, &y);
            if dir == Axis::Z {
                ring_edges(ring, &mut plan);
            }
            lo.extend(x);
            hi.extend(y);
        }
        for [i, j, k] in tris {
            m.tris.push([lo[k], lo[j], lo[i]]);
            m.tris.push([hi[i], hi[j], hi[k]]);
        }
    }
    if dir == Axis::Y {
        m.flip(); // (x, w, y) is a reflection
    }
    if dir != Axis::Z {
        bbox_rect(&m, &mut plan);
    }
    // the same at every level of detail
    let vol = letters::area(&at(16)?) * depth;
    Ok((m, vol, plan))
}

/// Profile prism between two rings (side faces from vertex pairs).
fn sides(m: &mut Mb, lo: &[u32], hi: &[u32]) {
    let n = lo.len();
    for k in 0..n {
        let j = (k + 1) % n;
        m.quad(lo[k], lo[j], hi[j], hi[k]);
    }
}

fn ring_edges(pts: &[V2], out: &mut Vec<(V2, V2)>) {
    for k in 0..pts.len() {
        out.push((pts[k], pts[(k + 1) % pts.len()]));
    }
}

/// `sides` for rings that turn or change shape: a quad that is not flat gets a middle point, so its
/// volume does not lean to one diagonal.
fn warped(m: &mut Mb, lo: &[u32], hi: &[u32]) {
    let n = lo.len();
    for k in 0..n {
        let j = (k + 1) % n;
        let q = [lo[k], lo[j], hi[j], hi[k]];
        let p = q.map(|i| m.pos[i as usize]);
        let (a, b, c) = (p[1] - p[0], p[2] - p[0], p[3] - p[0]);
        let size = a.len().max(b.len()).max(c.len());
        if a.cross(b).dot(c).abs() <= 1e-7 * size.powi(3) {
            m.quad(q[0], q[1], q[2], q[3]);
            continue;
        }
        let mid = m.v((p[0] + p[1] + p[2] + p[3]) * 0.25);
        (0..4).for_each(|i| m.tris.push([q[i], q[(i + 1) % 4], mid]));
    }
}

fn bbox_rect(m: &Mb, out: &mut Vec<(V2, V2)>) {
    let (mut lo, mut hi) = (v2(f64::MAX, f64::MAX), v2(f64::MIN, f64::MIN));
    for p in &m.pos {
        lo = v2(lo.x.min(p.x), lo.y.min(p.y));
        hi = v2(hi.x.max(p.x), hi.y.max(p.y));
    }
    if lo.x <= hi.x {
        ring_edges(&[lo, v2(hi.x, lo.y), hi, v2(lo.x, hi.y)], out);
    }
}

/// Rotation taking unit `a` to unit `b` (Rodrigues), applied to `v`.
pub(super) fn rotate_to(a: V3, b: V3, v: V3) -> V3 {
    let k = a.cross(b);
    let s = k.len();
    let c = a.dot(b);
    if s < 1e-12 {
        return v;
    }
    let k = k * (1.0 / s);
    v * c + k.cross(v) * s + k * (k.dot(v) * (1.0 - c))
}

/// Primitive body: (mesh, exact volume, plan lines).
/// The plant spec of a `plant` solid's expressions at the resolved values.
fn plant_spec(form: &Expr, dims: &[Expr; 4], leaf: &Expr, seed: &Expr, r: &Resolved, name: &str) -> Result<plant::Spec, FamilyError> {
    use plant::Form;
    let n = |e: &Expr| num(e, r, NUMBER, name);
    let l = |e: &Expr| num(e, r, LENGTH, name);
    let code = n(form)?;
    let form = Form::from_code(code).ok_or_else(|| gerr(name, format!("unknown plant form {code}")))?;
    Ok(plant::Spec {
        form,
        height: l(&dims[0])?,
        crown: l(&dims[1])?,
        trunk: l(&dims[2])?,
        clear: l(&dims[3])?,
        leaf: n(leaf)?,
        seed: n(seed)?.round() as i64 as u64,
    })
}

/// The plant a family grows at the resolved values: its first `plant` solid's spec, for the
/// planting properties of an export. None for a family without one.
pub fn plant_of(f: &Family, r: &Resolved) -> Option<plant::Spec> {
    f.solids.iter().find_map(|s| match &s.shape {
        Shape::Plant { form, dims, leaf, seed, .. } => plant_spec(form, dims, leaf, seed, r, &s.name).ok(),
        _ => None,
    })
}

/// Index in `Built::parts` of the first solid of a plant family that grows `organ`.
pub fn plant_part(f: &Family, r: &Resolved, organ: plant::Organ) -> Option<usize> {
    f.solids
        .iter()
        .filter(|s| !r.hidden.contains(&s.name))
        .position(|s| matches!(s.shape, Shape::Plant { organ: o, .. } if o == organ))
}

/// Stops a build between its steps once the clock, the work limit or the user says so.
fn go_on(name: &str) -> Result<(), FamilyError> {
    match crate::cancel::requested() {
        true => Err(gerr(name, "stopped")),
        false => Ok(()),
    }
}

/// The mesh of one solid, its triangles counted as work whether or not it is placed.
fn counted_shape(
    sh: &Shape,
    r: &Resolved,
    lod: Lod,
    name: &str,
) -> Result<(Mb, f64, Vec<(V2, V2)>), FamilyError> {
    go_on(name)?;
    let made = shape(sh, r, lod, name)?;
    crate::cancel::charge(made.0.tris.len());
    Ok(made)
}

fn shape(
    sh: &Shape,
    r: &Resolved,
    lod: Lod,
    name: &str,
) -> Result<(Mb, f64, Vec<(V2, V2)>), FamilyError> {
    let l = |e: &Expr| num(e, r, LENGTH, name);
    let mut m = Mb::default();
    let mut plan = vec![];
    let vol = match sh {
        Shape::Extrude {
            profile,
            dir,
            range,
        } => {
            if let Profile::Letters(t) = profile {
                return raised(t, *dir, range, r, lod, name);
            }
            let p = prof(profile, r, seg_for(&[profile], r, lod.segments(), name)?, name)?;
            let (a, b) = (l(&range[0])?, l(&range[1])?);
            let (a, b) = (a.min(b), a.max(b));
            if b - a <= 1e-9 {
                return Err(gerr(name, "extrusion has no depth"));
            }
            let map = |q: V2, w: f64| match dir {
                Axis::Z => v3(q.x, q.y, w),
                Axis::X => v3(w, q.x, q.y),
                Axis::Y => v3(q.x, w, q.y),
            };
            let lo: Vec<u32> = p.pts.iter().map(|q| m.v(map(*q, a))).collect();
            let hi: Vec<u32> = p.pts.iter().map(|q| m.v(map(*q, b))).collect();
            if p.hole.is_empty() {
                m.cap(&p.pts, &lo, true);
                m.cap(&p.pts, &hi, false);
            } else {
                let lo_h: Vec<u32> = p.hole.iter().map(|q| m.v(map(*q, a))).collect();
                let hi_h: Vec<u32> = p.hole.iter().map(|q| m.v(map(*q, b))).collect();
                annulus(&mut m, &lo, &lo_h, true);
                annulus(&mut m, &hi, &hi_h, false);
                sides(&mut m, &hi_h, &lo_h);
            }
            sides(&mut m, &lo, &hi);
            if *dir == Axis::Y {
                m.flip(); // (x, w, y) is a reflection
            }
            if *dir == Axis::Z {
                ring_edges(&p.pts, &mut plan);
                if !p.hole.is_empty() {
                    ring_edges(&p.hole, &mut plan);
                }
            } else {
                bbox_rect(&m, &mut plan);
            }
            p.area * (b - a)
        }
        Shape::Revolve {
            profile,
            axis,
            angle,
            dir,
            skin,
        } => {
            if let Some(k) = skin {
                return skin::skin(&k.form, *dir, k.open, k.thick.as_ref(), k.side, k.cap, r, lod, name);
            }
            let round = if r.sag.is_some() { seg_for(&[profile], r, lod.segments(), name)? } else { lod.segments() };
            let p = prof(profile, r, round, name)?;
            let (ax, ay) = (l(&axis[0])?, l(&axis[1])?);
            let th = num(angle, r, ANGLE, name)?;
            if th <= 1e-9 || th > TAU + 1e-9 {
                let got = smooth::short(th.to_degrees());
                let back = if got < 0.0 && got >= -360.0 { format!(": the same arc the other way round is angle {}deg with `turn` moved back by it", -got) } else { String::new() };
                return Err(gerr(name, format!("revolve angle must be in (0, 360deg]; `turn` moves where it starts; got {got}deg{back}")));
            }
            if p.pts.iter().chain(&p.hole).any(|q| q.x < -1e-9) {
                return Err(gerr(name, "revolve profile crosses the axis (r < 0): its points are (r, h), r from the axis and h along it; `axis` places the axis"));
            }
            let full = th > TAU - 1e-9;
            let seg = look::facets(lod.segments(), p.pts.iter().map(|q| q.x).fold(0.0, f64::max), r.sag);
            let n = ((seg as f64 * th / TAU).ceil() as usize).max(3);
            let rings = if full { n } else { n + 1 };
            // x is a cyclic relabelling of z (winding kept); y keeps the (x, z) axis of `Extrude`
            // and is a reflection, flipped below
            let at = |q: V2, k: usize| {
                let f = th * k as f64 / n as f64;
                let (c, s) = (ax + q.x * f.cos(), ay + q.x * f.sin());
                match dir {
                    Axis::Z => v3(c, s, q.y),
                    Axis::X => v3(q.y, c, s),
                    Axis::Y => v3(c, q.y, s),
                }
            };
            // a point on the axis is one vertex for every ring, so the mesh closes there
            let mut ids: Vec<Vec<u32>> = Vec::with_capacity(rings);
            for k in 0..rings {
                let ring = p
                    .pts
                    .iter()
                    .enumerate()
                    .map(|(i, q)| if k > 0 && q.x.abs() <= 1e-9 { ids[0][i] } else { m.v(at(*q, k)) })
                    .collect();
                ids.push(ring);
            }
            // the inner outline of a hollow profile: its own rings, faces turned inwards
            let hole: Vec<Vec<u32>> = if p.hole.is_empty() {
                vec![]
            } else {
                (0..rings).map(|k| p.hole.iter().map(|q| m.v(at(*q, k))).collect()).collect()
            };
            let np = p.pts.len();
            for k in 0..n {
                let (r0, r1) = (&ids[k], &ids[(k + 1) % rings]);
                for i in 0..np {
                    let j = (i + 1) % np;
                    // A=(i,φk) D=(i,φk+1) C=(j,φk+1) B=(j,φk): outward for a counter-clockwise profile
                    m.t(r0[i], r1[i], r1[j]);
                    m.t(r0[i], r1[j], r0[j]);
                }
                if let (Some(h0), Some(h1)) = (hole.get(k), hole.get((k + 1) % rings)) {
                    for i in 0..np {
                        let j = (i + 1) % np;
                        m.t(h0[i], h1[j], h1[i]);
                        m.t(h0[i], h0[j], h1[j]);
                    }
                }
            }
            if !full {
                let (first, last) = (ids[0].clone(), ids[rings - 1].clone());
                if hole.is_empty() {
                    m.cap(&p.pts, &first, false);
                    m.cap(&p.pts, &last, true);
                } else {
                    annulus(&mut m, &first, &hole[0], false);
                    annulus(&mut m, &last, &hole[rings - 1], true);
                }
            }
            if *dir == Axis::Y {
                m.flip();
            }
            if !full || *dir != Axis::Z {
                bbox_rect(&m, &mut plan);
            } else {
                let rmax = p.pts.iter().map(|q| q.x).fold(0.0, f64::max);
                let rmax = p.circle.map_or(rmax, |(c, rad)| c.x + rad);
                let n = lod.segments();
                let c: Vec<V2> = (0..n)
                    .map(|k| {
                        let t = TAU * k as f64 / n as f64;
                        v2(ax + rmax * t.cos(), ay + rmax * t.sin())
                    })
                    .collect();
                ring_edges(&c, &mut plan);
            }
            th * p.area * p.centroid.x
        }
        Shape::Sweep { profile, path, bend, vary, edges, more } => {
            if let Some(hx) = &vary.helix {
                let (x, plan) = turned((profile, hx), r, lod, false, name)?;
                return Ok((x.m, x.vol, plan));
            }
            curved::build(&mut m, &mut plan, profile, path, bend.as_ref(), vary, edges.as_ref(), more.as_deref(), r, lod, name)?
        }
        Shape::Blend {
            bottom,
            top,
            range,
            dir,
        } => {
            let seg = seg_for(&[bottom, top], r, lod.segments(), name)?;
            let (p0, p1) = (prof(bottom, r, seg, name)?, prof(top, r, seg, name)?);
            if !p0.hole.is_empty() || !p1.hole.is_empty() {
                return Err(gerr(name, HOLLOW_ONLY));
            }
            if p0.pts.len() != p1.pts.len() {
                return Err(gerr(
                    name,
                    format!(
                        "blend profiles differ in vertex count ({} and {}); loft joins different outlines",
                        p0.pts.len(),
                        p1.pts.len()
                    ),
                ));
            }
            let (a, b) = (l(&range[0])?, l(&range[1])?);
            if b - a <= 1e-9 {
                return Err(gerr(name, "blend top must be above bottom"));
            }
            let map = |q: V2, w: f64| match dir {
                Axis::Z => v3(q.x, q.y, w),
                Axis::X => v3(w, q.x, q.y),
                Axis::Y => v3(q.x, w, q.y),
            };
            let lo: Vec<u32> = p0.pts.iter().map(|q| m.v(map(*q, a))).collect();
            let hi: Vec<u32> = p1.pts.iter().map(|q| m.v(map(*q, b))).collect();
            m.cap(&p0.pts, &lo, true);
            m.cap(&p1.pts, &hi, false);
            sides(&mut m, &lo, &hi);
            if *dir == Axis::Y {
                m.flip();
            }
            if *dir == Axis::Z {
                ring_edges(&p0.pts, &mut plan);
                ring_edges(&p1.pts, &mut plan);
            } else {
                bbox_rect(&m, &mut plan);
            }
            let am = match (p0.circle, p1.circle) {
                (Some((_, r0)), Some((_, r1))) => std::f64::consts::PI * ((r0 + r1) / 2.0).powi(2),
                _ => {
                    let mid: Vec<V2> = p0
                        .pts
                        .iter()
                        .zip(&p1.pts)
                        .map(|(x, y)| (*x + *y) * 0.5)
                        .collect();
                    poly::area(&mid).abs()
                }
            };
            let (a0, a1) = match (p0.circle, p1.circle) {
                (Some(_), Some(_)) => (p0.area, p1.area),
                _ => (poly::area(&p0.pts), poly::area(&p1.pts)),
            };
            (b - a) / 6.0 * (a0 + 4.0 * am + a1)
        }
        Shape::Loft { sections, at, dir, round, chamfer, shell, skin, edges } => {
            if let Some(k) = skin {
                return skin::skin(&k.form, *dir, k.open, k.thick.as_ref(), k.side, k.cap, r, lod, name);
            }
            let ru = edges.as_ref().map(|e| rule(e, r, name)).transpose()?;
            let hollow = |p: &Profile| matches!(p, Profile::Ring(_) | Profile::Frame(_));
            if sections.iter().any(hollow) && !sections.iter().all(hollow) {
                return Err(gerr(name, "a loft is hollow in every outline or in none; ring and frame outlines"));
            }
            let mesh_at = |segments: usize| -> Result<(Mb, smooth::Loft), FamilyError> {
                let same = sections.windows(2).all(|w| same_kind(&w[0], &w[1]));
                let mut z = at.iter().map(|e| l(e)).collect::<Result<Vec<f64>, _>>()?;
                if sections.len() == 2 && sections[0] == sections[1] && z[0] > z[1] {
                    z.swap(0, 1);
                }
                if z.windows(2).any(|w| w[1] - w[0] <= 1e-6) {
                    return Err(gerr(name, format!("heights in z() must grow from the first outline to the last, got {z:?} m")));
                }
                let height = z[z.len() - 1] - z[0];
                // per section: outline, inner outline and how their segments follow the edges
                let mut secs = vec![];
                for p in sections {
                    let mut q = prof(p, r, segments, name)?;
                    let (orig, orig_hole) = (q.pts.clone(), q.hole.clone());
                    let (o, h) = match &ru {
                        Some(ru) if cornered(p) && ru.sides(Some(*dir), height) => side_corners(&mut q, ru, segments, name),
                        _ => (edges::Rounded::plain(&q.pts), edges::Rounded::plain(&q.hole)),
                    };
                    secs.push((q.pts, q.hole, o, h, orig, orig_hole, !cornered(p)));
                }
                let mut pts: Vec<Vec<V2>> = secs.iter().map(|s| s.0.clone()).collect();
                let holes: Vec<Vec<V2>> = if secs[0].1.is_empty() { vec![] } else { secs.iter().map(|s| s.1.clone()).collect() };
                let joined = !same || pts.windows(2).any(|w| w[0].len() != w[1].len());
                if !holes.is_empty() && (joined || holes.windows(2).any(|w| w[0].len() != w[1].len())) {
                    return Err(gerr(name, "hollow loft outlines must be of one kind with equal point counts"));
                }
                if joined {
                    pts = sweep::matched(&pts);
                }
                let rd = round.iter().map(|e| l(e)).collect::<Result<Vec<f64>, _>>()?;
                let round = match (rd.as_slice(), shell.is_empty()) {
                    ([], _) => [0.0, 0.0],
                    ([a], false) => [*a, 0.0],
                    ([a], true) => [*a, *a],
                    (v, _) => [v[0], v[1]],
                };
                let walls = shell.iter().map(|e| l(e)).collect::<Result<Vec<f64>, _>>()?;
                let (shell, floor) = (walls.first().copied(), walls.last().copied().unwrap_or(0.0));
                let tube = shell.is_some() && floor == 0.0;
                let mut loft = smooth::Loft {
                    sections: pts,
                    holes,
                    z,
                    round,
                    chamfer: *chamfer,
                    run: 1.0,
                    weights: [vec![], vec![]],
                    hole_weights: [vec![], vec![]],
                    shell,
                    floor,
                    strict: false,
                };
                // 2.1.0 had no edges() on a loft and no hollow loft
                loft.strict = ru.is_some() || !loft.holes.is_empty();
                let rings = match &ru {
                    None => loft.rings(segments).map_err(|e| gerr(name, e))?,
                    Some(ru) => {
                        // the end edges the rule takes, carried onto the rounded outline
                        let last = secs.len() - 1;
                        let mut any = false;
                        for (k, on, s) in [(0, ru.bottom, &secs[0]), (1, ru.top, &secs[last])] {
                            let (_, _, o, h, orig, orig_hole, smooth) = s;
                            let w = |e: &edges::Rounded, src: &[V2]| {
                                if on { e.carry(&ru.end_edges(src, *dir, *smooth)) } else { vec![0.0; e.pts.len()] }
                            };
                            let (wo, wh) = (w(o, orig), w(h, orig_hole));
                            any |= wo.iter().chain(&wh).any(|x| *x > 0.0);
                            if joined {
                                // matched outlines have new points: an end the rule takes is rounded whole
                                let n = loft.sections[0].len();
                                loft.weights[k] = if wo.iter().chain(&wh).any(|x| *x > 0.0) { vec![] } else { vec![0.0; n] };
                            } else {
                                loft.weights[k] = wo;
                                loft.hole_weights[k] = wh;
                            }
                        }
                        // a chamfer is `a` across the end face and `b` down the side
                        let down = if ru.chamfer { ru.b } else { ru.a };
                        let end = |k: usize| loft.weights[k].is_empty() || loft.weights[k].iter().chain(&loft.hole_weights[k]).any(|x| *x > 0.0);
                        loft.round = [if end(0) { down } else { 0.0 }, if end(1) { down } else { 0.0 }];
                        loft.chamfer = ru.chamfer;
                        loft.run = if ru.chamfer { ru.a / ru.b } else { 1.0 };
                        let (rings, fit) = loft.rings_fitted(segments).map_err(|e| gerr(name, e))?;
                        // rounded side corners are polygons: the end ring stops a facet short of them
                        if any && fit < NOTE_FIT * (std::f64::consts::PI / segments as f64).cos() {
                            note(name, format!("end edge {} cut to {} to fit the body", mm(ru.a), mm(ru.a * fit)));
                        }
                        rings
                    }
                };
                let moved = loft.shell.is_some() || loft.round != [0.0, 0.0];
                if !loft.strict && moved && rings.iter().any(|r| !smooth::clear(&r.1)) {
                    note(name, "round or shell crosses itself in a narrow place of the outline; make it smaller".to_string());
                }
                let mut m = Mb::default();
                let place = |m: &mut Mb, w: f64, pts: &[V2]| -> Vec<u32> {
                    pts.iter()
                        .map(|q| {
                            m.v(match dir {
                                Axis::Z => v3(q.x, q.y, w),
                                Axis::X => v3(w, q.x, q.y),
                                Axis::Y => v3(q.x, w, q.y),
                            })
                        })
                        .collect()
                };
                let ids: Vec<Vec<u32>> = rings.iter().map(|(w, o, _)| place(&mut m, *w, o)).collect();
                let hids: Vec<Vec<u32>> = rings.iter().map(|(w, _, h)| place(&mut m, *w, h)).collect();
                let last = ids.len() - 1;
                if !loft.holes.is_empty() {
                    ring_cap(&mut m, &rings[0].1, &ids[0], &rings[0].2, &hids[0], true);
                    ring_cap(&mut m, &rings[last].1, &ids[last], &rings[last].2, &hids[last], false);
                } else if tube {
                    // the inside comes back down to the first ring
                    sides(&mut m, &ids[last], &ids[0]);
                } else {
                    for (k, flip) in [(0, true), (last, false)] {
                        if ru.is_some() {
                            // rounded ends keep their repeated points: the sides use every one
                            m.cap(&rings[k].1, &ids[k], flip);
                        } else if !joined || !m.cap_all(&rings[k].1, &ids[k], flip) {
                            m.cap_distinct(&rings[k].1, &ids[k], flip);
                        }
                    }
                }
                for k in 0..last {
                    sides(&mut m, &ids[k], &ids[k + 1]);
                    if !loft.holes.is_empty() {
                        sides(&mut m, &hids[k + 1], &hids[k]);
                    }
                }
                if *dir == Axis::Y {
                    m.flip();
                }
                Ok((m, loft))
            };
            let secs: Vec<&Profile> = sections.iter().collect();
            let (body, loft) = mesh_at(seg_for(&secs, r, lod.segments(), name)?)?;
            m = body;
            if *dir == Axis::Z {
                loft.sections.iter().chain(&loft.holes).for_each(|s| ring_edges(s, &mut plan));
            } else {
                bbox_rect(&m, &mut plan);
            }
            // one fixed fine mesh, so the volume is the same at every level of detail
            mesh_at(96)?.0.volume()
        }
        Shape::Mesh { body, scale, thick } => {
            let s = match scale {
                None => v3(1.0, 1.0, 1.0),
                Some(f) => {
                    let mut k = [1.0; 3];
                    for i in 0..3 {
                        k[i] = num(&f[i], r, NUMBER, name)?;
                        if !(k[i].is_finite() && k[i] > 1e-6) {
                            return Err(gerr(name, "mesh scale must be positive"));
                        }
                    }
                    v3(k[0], k[1], k[2])
                }
            };
            let sheet = match thick {
                None => None,
                Some(k) => {
                    let t = num(&k.0, r, LENGTH, name)?;
                    if !(t.is_finite() && t > 1e-6) {
                        return Err(gerr(name, "thick(t) must be a positive length"));
                    }
                    let (a, b) = match k.1 {
                        Side::Out => (0.0, t),
                        Side::In => (0.0, -t),
                        Side::Both => (-t / 2.0, t / 2.0),
                    };
                    let w = body.welded();
                    let w = super::meshbody::MeshBody { pos: w.pos.iter().map(|p| v3(p.x * s.x, p.y * s.y, p.z * s.z)).collect(), tris: w.tris };
                    let (w, thin) = w.thicken_thinnest(a, b).map_err(|e| gerr(name, e))?;
                    if let Some((share, p)) = thin.filter(|t| t.0 < 0.95) {
                        note(name, format!("thick(): the wall is only {} at a sharp crease near ({}, {}, {}), asked {}", mm(t * share), mm(p.x), mm(p.y), mm(p.z), mm(t)));
                    }
                    Some(w)
                }
            };
            match &sheet {
                Some(w) => {
                    m.pos.extend(w.pos.iter().copied());
                    for t in &w.tris {
                        m.t(t[0], t[1], t[2]);
                    }
                }
                None => {
                    for p in &body.pos {
                        m.pos.push(v3(p.x * s.x, p.y * s.y, p.z * s.z));
                    }
                    for t in &body.tris {
                        m.t(t[0], t[1], t[2]);
                    }
                }
            }
            let pts: Vec<V2> = m.pos.iter().map(|p| v2(p.x, p.y)).collect();
            let hull = hull(&pts);
            if hull.len() >= 3 {
                ring_edges(&hull, &mut plan);
            }
            if sheet.is_some() || body.welded().closed() {
                m.volume().abs()
            } else {
                0.0
            }
        }
        Shape::Plant { organ, form, dims, leaf, seed } => {
            use super::plant;
            let spec = plant_spec(form, dims, leaf, seed, r, name)?;
            spec.check().map_err(|e| gerr(name, e))?;
            let g = plant::grow(&spec, *organ, lod);
            m.pos = g.pos;
            m.tris = g.tris;
            plan = g.plan;
            g.volume
        }
        Shape::Feature { tl } => {
            let b = feature_body(tl, r).map_err(|e| gerr(name, e))?;
            let mesh = b.to_mesh();
            m.pos = mesh.positions;
            for t in &mesh.triangles {
                m.t(t[0], t[1], t[2]);
            }
            let pts: Vec<V2> = m.pos.iter().map(|p| v2(p.x, p.y)).collect();
            let hull = hull(&pts);
            if hull.len() >= 3 {
                ring_edges(&hull, &mut plan);
            }
            b.volume()
        }
    };
    Ok((m, vol, plan))
}

/// Outlines whose points answer one another in order.
fn same_kind(a: &Profile, b: &Profile) -> bool {
    match (a, b) {
        (Profile::Curve(a, _), Profile::Curve(b, _)) => a == b,
        (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// Body of a component timeline: parameters named like family parameters take their resolved
/// values. One shared node cache, so instances differing in one value rebuild only what
/// depends on it.
fn feature_body(tl: &crate::feature::Timeline, r: &Resolved) -> Result<crate::csg::Body, String> {
    use crate::feature::{rebuild, standard, Cache};
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let mut t = tl.clone();
    for p in &mut t.params {
        if let Some(q) = r.nums.get(&p.name) {
            p.expr = super::expr::literal(*q);
        }
    }
    let mut c = CACHE
        .get_or_init(|| Mutex::new(Cache::new(256)))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let out = rebuild(&t, standard(), &mut c, 0).map_err(|e| e.to_string())?;
    // the body before the stopped step, or the leaves joined half way, is not the family's
    if crate::cancel::requested() {
        return Err("cancelled".into());
    }
    if out.body.is_some() {
        return Ok(out.body.unwrap());
    }
    Err(match out.first_error() {
        Some((id, m)) => {
            let n = t.node(id).map_or(String::new(), |n| n.name.clone());
            format!("feature {n}: {m}")
        }
        None => "the timeline builds nothing".into(),
    })
}

/// Convex hull, counter-clockwise (monotone chain).
fn hull(p: &[V2]) -> Vec<V2> {
    let mut pts: Vec<V2> = p.to_vec();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| (*a - *b).len() < 1e-9);
    if pts.len() < 3 {
        return pts;
    }
    let half = |it: &mut dyn Iterator<Item = V2>| {
        let mut h: Vec<V2> = vec![];
        for q in it {
            while h.len() >= 2 && cross(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
        h
    };
    let mut lo = half(&mut pts.iter().copied());
    lo.extend(half(&mut pts.iter().rev().copied()));
    lo
}

fn symbol_lines(
    s: &SymShape,
    r: &Resolved,
    lod: Lod,
    out: &mut Vec<(V2, V2)>,
) -> Result<(), FamilyError> {
    let l = |e: &Expr| num(e, r, LENGTH, "symbol");
    let arc = |c: V2, rad: f64, a0: f64, a1: f64, out: &mut Vec<(V2, V2)>| {
        let n = ((lod.segments() as f64 * (a1 - a0).abs() / TAU).ceil() as usize).max(2);
        let at = |k: usize| {
            let t = a0 + (a1 - a0) * k as f64 / n as f64;
            v2(c.x + rad * t.cos(), c.y + rad * t.sin())
        };
        for k in 0..n {
            out.push((at(k), at(k + 1)));
        }
    };
    match s {
        SymShape::Line(a) => out.push((v2(l(&a[0])?, l(&a[1])?), v2(l(&a[2])?, l(&a[3])?))),
        SymShape::Rect(a) => {
            let (x0, y0, x1, y1) = (l(&a[0])?, l(&a[1])?, l(&a[2])?, l(&a[3])?);
            ring_edges(&[v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)], out);
        }
        SymShape::Circle(a) => arc(v2(l(&a[0])?, l(&a[1])?), l(&a[2])?, 0.0, TAU, out),
        SymShape::Arc(a) => {
            let (a0, a1) = (
                num(&a[3], r, ANGLE, "symbol")?,
                num(&a[4], r, ANGLE, "symbol")?,
            );
            arc(v2(l(&a[0])?, l(&a[1])?), l(&a[2])?, a0, a1, out)
        }
        SymShape::Outline(p) => {
            let q = prof(p, r, seg_for(&[p], r, lod.segments(), "symbol")?, "symbol")?;
            ring_edges(&q.pts, out);
            ring_edges(&q.hole, out);
        }
        SymShape::Drawn(i, closed) => {
            let t = outline::track(i, r, lod.segments(), *closed, "symbol")?;
            let pts: Vec<V2> = t.pts.iter().map(|p| v2(p.x, p.y)).collect();
            out.extend(pts.windows(2).map(|w| (w[0], w[1])));
            if *closed && pts.len() > 2 {
                out.push((pts[pts.len() - 1], pts[0]));
            }
        }
        SymShape::Poly(p, closed) => {
            let mut pts = vec![];
            for q in p {
                pts.push(v2(l(&q[0])?, l(&q[1])?));
            }
            for w in pts.windows(2) {
                out.push((w[0], w[1]));
            }
            if *closed && pts.len() > 2 {
                out.push((pts[pts.len() - 1], pts[0]));
            }
        }
    }
    Ok(())
}

fn inside(a: &[V3; 2], b: &[V3; 2]) -> bool {
    let e = 1e-9;
    a[0].x >= b[0].x - e
        && a[0].y >= b[0].y - e
        && a[0].z >= b[0].z - e
        && a[1].x <= b[1].x + e
        && a[1].y <= b[1].y + e
        && a[1].z <= b[1].z + e
}

/// What a void names to cut the wall, floor, ceiling or face its family is placed on.
pub const HOST: &str = "host";

/// Note on a body shown whole because its voids were not cut out of its mesh.
pub const NOT_CUT: &str = "its holes and cuts could not be cut into the shape";

/// Work one build may spend cutting voids, in operand triangles (well under 0.1 s); a count,
/// not a clock, so volumes do not depend on the machine. Past it the display stays uncut and
/// the voids count whole.
pub const CUT_WORK_MAX: usize = 100_000;

/// What a build works out about its voids.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Cut {
    /// Count them whole (checks).
    Check,
    /// Measure what they take from the bodies (quantities).
    Measure,
    /// `Measure`, and cut them out of the display mesh at medium and fine.
    Show,
    /// `Show` with every helix as its plain rod.
    Plain,
    /// `Show` for a picture only: below the fine level a group with ridges is measured as drawn,
    /// so it needs no fine boolean.
    Screen,
}

/// `body`, a copy placed by `tf`, minus the voids `hits`, and the volume they took; voids whose
/// boxes are apart go in one boolean. None when nothing hits, when the mesh boolean refuses, or
/// past the work cap: the caller keeps the body whole.
fn subtract(body: &Mb, tf: &Tf, hits: &[&Mb], work: &mut memo::Work) -> Option<(Mesh, f64)> {
    use crate::csg::BoolOp;
    if hits.is_empty() {
        return None;
    }
    let back = tf.back();
    let body = [memo::local(body, &back)];
    let tools: Vec<Mb> = hits.iter().map(|m| memo::local(m, &back)).collect();
    let k = memo::key(BoolOp::Subtract, [&body[..], &tools[..]].into_iter());
    let left = work.left(k, CUT_WORK_MAX);
    if left == Some(0) {
        return None;
    }
    let mut over = false;
    let made = memo::get(k, || {
        memo::count_one();
        let done = cut_out(&body[0], &tools, left.unwrap_or(usize::MAX));
        over = done.is_none();
        done
    });
    let out = made.as_ref().and_then(|m| m.mesh.as_ref().ok()).map_or(0, |m| m.triangles.len());
    crate::cancel::charge(made.as_ref().map_or(CUT_WORK_MAX, |m| m.work) + out);
    let Some(made) = made else {
        if over {
            work.pay(k, usize::MAX, CUT_WORK_MAX);
        }
        return None;
    };
    if !work.pay(k, made.work, CUT_WORK_MAX) {
        return None;
    }
    let mesh = made.mesh.as_ref().ok()?;
    let whole = Mb { pos: mesh.positions.clone(), tris: mesh.triangles.clone() };
    let (m, _) = placed(&whole, &[], tf);
    Some((Mesh { positions: m.pos, triangles: m.tris, face_of: mesh.face_of.clone() }, made.taken))
}

/// `subtract` in the frame of the body; None when it takes more than `max` work.
fn cut_out(body: &Mb, tools: &[Mb], max: usize) -> Option<memo::Kept> {
    use crate::csg::BoolOp;
    let vol = |m: &Mesh| Mb { pos: m.positions.clone(), tris: m.triangles.clone() }.volume().abs();
    // batches of voids whose boxes are apart: one boolean each
    let boxes: Vec<[V3; 2]> = tools.iter().map(bounds).collect();
    let mut batches: Vec<Vec<usize>> = vec![];
    for k in 0..tools.len() {
        match batches.iter_mut().find(|bt| bt.iter().all(|&j| apart(&boxes[j], &boxes[k]))) {
            Some(bt) => bt.push(k),
            None => batches.push(vec![k]),
        }
    }
    let mut cur = welded(&[body]);
    let before = vol(&cur);
    let mut work = 0;
    for (lap, bt) in batches.into_iter().enumerate() {
        let tool = welded(&bt.iter().map(|&k| &tools[k]).collect::<Vec<_>>());
        work += cur.triangles.len() + tool.triangles.len();
        if work > max {
            return None;
        }
        if crate::cancel::requested() {
            return Some(memo::Kept { mesh: Err("stopped".into()), taken: 0.0, work, checks: 0 });
        }
        match crate::csg2::mesh_boolean_after(&cur, &tool, BoolOp::Subtract, crate::Tol::default(), lap > 0) {
            Ok(r) => cur = r.mesh,
            Err(e) => return Some(memo::Kept { mesh: Err(e.to_string()), taken: 0.0, work, checks: 0 }),
        }
    }
    let taken = before - vol(&cur);
    Some(memo::Kept { mesh: Ok(cur), taken, work, checks: 0 })
}

/// Closed bodies as one mesh, each welded so the mesh booleans see them closed.
fn welded(ms: &[&Mb]) -> Mesh {
    let mut out = Mesh::default();
    for m in ms {
        let own = super::meshbody::MeshBody { pos: m.pos.clone(), tris: m.tris.clone() };
        let mut w = own.welded();
        // a closed body finer than the weld (a small thread) would fold: it stays as it is
        if w.pos.len() < own.pos.len() && own.closed() {
            w = own;
        }
        let base = out.positions.len() as u32;
        out.positions.extend(w.pos);
        out.triangles.extend(w.tris.iter().map(|t| t.map(|i| i + base)));
    }
    out.face_of = vec![0; out.triangles.len()];
    out
}

/// The one body of a `union`, `subtract` or `intersect` group from the placed copies of each of
/// its parts, in the order of `parts(...)`; None when a part it needs has no copy (hidden).
/// Copies of the group that keep apart are worked out one by one, alike ones once.
fn joined(op: crate::csg::BoolOp, each: &[Vec<(Mb, Tf)>], name: &str) -> Result<Option<Mb>, FamilyError> {
    use crate::csg::BoolOp;
    let word = super::repeat::OPS.iter().find(|o| o.1 == op).map_or("", |o| o.0);
    if each[0].is_empty() || (op == BoolOp::Intersect && each.iter().any(|ms| ms.is_empty())) {
        return Ok(None);
    }
    let all: Vec<(usize, &(Mb, Tf))> = each.iter().enumerate().flat_map(|(p, ms)| ms.iter().map(move |m| (p, m))).collect();
    let boxes: Vec<[V3; 2]> = all.iter().map(|x| bounds(&x.1 .0)).collect();
    let mut out = Mb::default();
    for c in memo::clusters(&boxes) {
        let tf = all[c[0]].1 .1;
        let back = tf.back();
        let mut parts: Vec<Vec<Mb>> = each.iter().map(|_| vec![]).collect();
        c.iter().for_each(|&i| parts[all[i].0].push(memo::local(&all[i].1 .0, &back)));
        let empty = match op {
            BoolOp::Subtract => parts[0].is_empty(),
            BoolOp::Intersect => parts.iter().any(|p| p.is_empty()),
            BoolOp::Union => false,
        };
        if empty {
            continue;
        }
        go_on(name)?;
        crate::cancel::charge(parts.iter().flatten().map(|m| m.tris.len()).sum());
        let made = memo::get(memo::key(op, parts.iter().map(|p| &p[..])), || {
            if c.len() > 1 {
                memo::count_one();
            }
            Some(memo::Kept { mesh: joined_one(op, &parts), taken: 0.0, work: 0, checks: 0 })
        });
        let fail = |e: &str| gerr(name, format!("{word} of its parts fails: {e}"));
        // a stop keeps nothing: the caller tells it from a refusal by `cancel::requested`
        let Some(made) = made else { return Err(fail("stopped")) };
        let mesh = made.mesh.as_ref().map_err(|e| fail(e))?;
        crate::cancel::charge(mesh.triangles.len());
        let (m, _) = placed(&Mb { pos: mesh.positions.clone(), tris: mesh.triangles.clone() }, &[], &tf);
        let base = out.pos.len() as u32;
        out.pos.extend(m.pos);
        out.tris.extend(m.tris.iter().map(|t| t.map(|i| i + base)));
    }
    if out.tris.is_empty() {
        let why = match op {
            BoolOp::Intersect => "the parts do not overlap",
            _ => "the first part is taken away whole",
        };
        return Err(gerr(name, format!("{word} leaves nothing: {why}")));
    }
    Ok(Some(out))
}

/// `joined` for parts that meet one another, in the frame of the first of them.
fn joined_one(op: crate::csg::BoolOp, parts: &[Vec<Mb>]) -> Result<Mesh, String> {
    use crate::csg::BoolOp;
    // all copies of one part as one body
    let whole = |ms: &[Mb]| match ms.split_first() {
        Some((first, rest)) => memo::fold(welded(&[first]), rest, BoolOp::Union, false),
        None => Ok(Mesh::default()),
    };
    let mut parts = parts.iter().filter(|p| !p.is_empty());
    let Some(first) = parts.next() else { return Ok(Mesh::default()) };
    let mut acc = whole(first)?;
    for ms in parts {
        acc = match op {
            BoolOp::Intersect => {
                let b = whole(ms)?;
                memo::fold(acc, &[Mb { pos: b.positions, tris: b.triangles }], op, false)?
            }
            _ => memo::fold(acc, ms, op, false)?,
        };
    }
    Ok(acc)
}

fn apart(a: &[V3; 2], b: &[V3; 2]) -> bool {
    let e = 1e-9;
    a[0].x >= b[1].x - e
        || a[0].y >= b[1].y - e
        || a[0].z >= b[1].z - e
        || a[1].x <= b[0].x + e
        || a[1].y <= b[0].y + e
        || a[1].z <= b[0].z + e
}

/// A member `build_lenient` left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Fault {
    /// Nested families from the outside in, as their definitions are named.
    pub family: Vec<String>,
    /// Solid, cut or nest; `symbol` for a plan symbol.
    pub name: String,
    pub msg: String,
    /// Which plan symbol of the family.
    pub symbol: Option<usize>,
    /// Box of the family's solids, for a cut that leaves it.
    pub bbox: Option<[V3; 2]>,
    /// The cut does not touch that box at all.
    pub miss: bool,
}

impl Fault {
    pub(super) fn of(name: &str, e: FamilyError) -> Fault {
        let msg = match e {
            FamilyError::Geometry { msg, .. } => msg,
            e => e.to_string(),
        };
        Fault { family: vec![], name: name.into(), msg, symbol: None, bbox: None, miss: false }
    }
}

fn bounds(m: &Mb) -> [V3; 2] {
    let mut b = [
        v3(f64::MAX, f64::MAX, f64::MAX),
        v3(f64::MIN, f64::MIN, f64::MIN),
    ];
    for p in &m.pos {
        b[0] = v3(b[0].x.min(p.x), b[0].y.min(p.y), b[0].z.min(p.z));
        b[1] = v3(b[1].x.max(p.x), b[1].y.max(p.y), b[1].z.max(p.z));
    }
    b
}

/// `b` is `base` itself plus or minus something, or `base` is zero: `b` is a signed offset from it.
fn offset_of(base: &Expr, b: &Expr) -> bool {
    let zero = matches!(base, Expr::Num(q) if q.v == 0.0);
    let holds = |e: &Expr| matches!(e, Expr::Bin(Op::Add | Op::Sub, x, y) if **x == *base || **y == *base || offset_of(base, x));
    zero || holds(b)
}

impl Family {
    /// The first body that `new` turns inside out against `old`: (form, mm before, mm after).
    pub fn turned_inside_out(&self, old: &Resolved, new: &Resolved) -> Option<(String, f64, f64)> {
        fn sides<'a>(p: &'a Profile, out: &mut Vec<[&'a Expr; 2]>) {
            if let Profile::Rect([x0, y0, x1, y1]) | Profile::Frame([x0, y0, x1, y1, _]) = p {
                out.extend([[x0, x1], [y0, y1]]);
            }
        }
        for s in &self.solids {
            if new.hidden.contains(&s.name) || old.hidden.contains(&s.name) {
                continue;
            }
            // a polygon that mirrors (a slope gone negative) is still a sound body; only extents count
            let (mut spans, mut outlines) = (vec![], vec![]);
            match &s.shape {
                Shape::Extrude { profile, range, .. } => {
                    spans.push([&range[0], &range[1]]);
                    outlines.push(profile);
                }
                Shape::Revolve { profile, .. } | Shape::Sweep { profile, .. } => outlines.push(profile),
                Shape::Blend { bottom, top, range, .. } => {
                    spans.push([&range[0], &range[1]]);
                    outlines.extend([bottom, top]);
                }
                Shape::Loft { sections, at, .. } => {
                    spans.extend(at.windows(2).map(|w| [&w[0], &w[1]]));
                    outlines.extend(sections);
                }
                _ => continue,
            }
            outlines.iter().for_each(|p| sides(p, &mut spans));
            // a formula over a pattern's counter has no value here
            let at = |e: &Expr, r: &Resolved| num(e, r, LENGTH, &s.name).ok();
            let turned = |was: f64, is: f64| was.abs() > 1e-9 && is.abs() > 1e-9 && was.signum() != is.signum();
            let mm = |v: f64| (v * 10000.0).round() / 10.0;
            let said = |a: &Expr, b: &Expr| {
                let mut v = vec![];
                a.vars(&mut v);
                b.vars(&mut v);
                v.sort();
                v.dedup();
                if v.is_empty() { s.name.clone() } else { format!("{} ({})", s.name, v.join(", ")) }
            };
            for [a, b] in spans {
                let span = |r: &Resolved| Some(at(b, r)? - at(a, r)?);
                if let (Some(was), Some(is)) = (span(old), span(new)) {
                    if turned(was, is) {
                        return Some((said(a, b), mm(was), mm(is)));
                    }
                }
            }
            // a polygon side along an axis between two sizes must keep its direction; a corner set
            // off a fixed base by a signed value (a slope) may cross it
            for p in outlines {
                let Profile::Poly(points) = p else { continue };
                for (i, from) in points.iter().enumerate() {
                    let to = &points[(i + 1) % points.len()];
                    for axis in 0..2 {
                        let (a, b) = (&from[axis], &to[axis]);
                        let level = |r: &Resolved| Some((at(&to[1 - axis], r)? - at(&from[1 - axis], r)?).abs() < 1e-9);
                        let span = |r: &Resolved| Some(at(b, r)? - at(a, r)?);
                        if level(old) != Some(true) || level(new) != Some(true) || offset_of(a, b) || offset_of(b, a) {
                            continue;
                        }
                        if let (Some(was), Some(is)) = (span(old), span(new)) {
                            if turned(was, is) {
                                return Some((said(a, b), mm(was), mm(is)));
                            }
                        }
                    }
                }
            }
        }
        None
    }

    /// Body from the resolved values (`resolve`) at level of detail `lod`.
    pub fn build(&self, r: &Resolved, lod: Lod) -> Result<Built, FamilyError> {
        self.build_in(r, lod, None, Cut::Measure)
    }

    /// `build` for checks that only ask whether it builds: a void counts whole in the volume
    /// unless that leaves nothing, so a library part with many bores checks fast.
    pub fn build_check(&self, r: &Resolved, lod: Lod) -> Result<Built, FamilyError> {
        self.build_in(r, lod, None, Cut::Check)
    }

    /// `build` with the voids cut out of the display mesh at medium and fine, for what is shown
    /// (the viewport, exports); checks and quantities use `build`, which leaves them whole.
    pub fn build_shown(&self, r: &Resolved, lod: Lod) -> Result<Built, FamilyError> {
        self.build_in(r, lod, None, Cut::Show)
    }

    /// `build_shown` for a picture only: its volume and area are not to be listed.
    pub fn build_screen(&self, r: &Resolved, lod: Lod) -> Result<Built, FamilyError> {
        self.build_in(r, lod, None, Cut::Screen)
    }

    /// `build_lenient` with the voids cut out of the display mesh, as `build_shown`.
    pub fn build_lenient_shown(&self, r: &Resolved, lod: Lod) -> Result<(Built, Vec<Fault>), FamilyError> {
        self.lenient(r, lod, Cut::Show)
    }

    fn lenient(&self, r: &Resolved, lod: Lod, cut: Cut) -> Result<(Built, Vec<Fault>), FamilyError> {
        let first = match self.build_in(r, lod, None, cut) {
            Ok(b) => return Ok((b, vec![])),
            Err(e) => e,
        };
        let mut faults = vec![];
        let b = self.build_in(r, lod, Some(&mut faults), cut)?;
        if b.mesh.triangles.is_empty() && b.plan.is_empty() {
            return Err(first);
        }
        Ok((b, faults))
    }

    /// The picture for the 3D view: as `build_lenient`, but a body over the triangle cap of its
    /// level is drawn at the next coarser level (the flag says it was). Exports and schedules
    /// use `build`, which always gives the level asked for.
    pub fn build_view(&self, r: &Resolved, lod: Lod) -> Result<(Built, bool), FamilyError> {
        let (b, _) = self.lenient(r, lod, Cut::Screen)?;
        Ok(self.within_budget(r, lod, b, false))
    }

    /// Free-form meshes and plants are what they are and stay.
    fn within_budget(&self, r: &Resolved, lod: Lod, b: Built, cut: bool) -> (Built, bool) {
        let lower = match lod {
            Lod::Coarse => return (b, cut),
            Lod::Medium => Lod::Coarse,
            Lod::Fine => Lod::Medium,
        };
        let fixed = self.solids.iter().any(|s| matches!(s.shape, Shape::Mesh { .. } | Shape::Plant { .. }));
        if fixed || b.mesh.triangles.len() <= look::tri_cap(lod) {
            return (b, cut);
        }
        // the ridges of a helix go first, the rest keeps its level
        if b.helix && lod != Lod::Coarse {
            if let Ok(p) = self.build_in(r, lod, None, Cut::Plain) {
                if p.mesh.triangles.len() <= look::tri_cap(lod) {
                    let mut notes = b.notes;
                    notes.push((self.name.clone(), format!("with its ridges it is over {} triangles, so the view shows plain rods in their place", look::tri_cap(lod))));
                    return (Built { mesh: p.mesh, notes, ..b }, true);
                }
            }
        }
        if let (None, Some(sag)) = (r.sag, look::view_sag(lod)) {
            let fewer = Resolved { sag: Some(sag), ..r.clone() };
            match self.build_in(&fewer, lod, None, Cut::Screen) {
                Ok(c) if c.mesh.triangles.len() <= look::tri_cap(lod) => return (c, cut),
                _ => {}
            }
        }
        match self.build_in(r, lower, None, Cut::Screen) {
            Ok(c) => self.within_budget(r, lower, c, true),
            Err(_) => (b, cut),
        }
    }

    /// `b`, the medium body, as a picture of the family alone shows it: a helix at the fine level,
    /// where its ridges are, within the budget of that level.
    pub fn pictured(&self, r: &Resolved, b: Built) -> Built {
        if !b.helix {
            return b;
        }
        self.build_view(r, Lod::Fine).map_or(b, |x| x.0)
    }

    /// The placed copies of each part of a group at the fine level, and the volume and area to add
    /// for its helices drawn as plain rods; `plain`: all of them.
    fn members(&self, op: crate::csg::BoolOp, g: &super::repeat::Group, r: &Resolved, plain: bool) -> Result<(Vec<Vec<(Mb, Tf)>>, [f64; 2]), FamilyError> {
        use crate::csg::BoolOp;
        let (mut out, mut more) = (vec![], [0.0; 2]);
        for (k, p) in g.parts.iter().enumerate() {
            let mut l = vec![];
            for s in self.solids.iter().filter(|s| s.name == *p && !r.hidden.contains(&s.name)) {
                for c in self.copies_of(s, r, Lod::Fine, plain)? {
                    if let Some(area) = c.skin.filter(|_| c.plain && op != BoolOp::Intersect) {
                        let (n, side) = (c.tfs.len() as f64, if op == BoolOp::Subtract && k > 0 { -1.0 } else { 1.0 });
                        more[0] += side * n * (c.body.1 - c.body.0.volume());
                        more[1] += n * (area - c.body.0.area());
                    }
                    l.extend(c.tfs.iter().map(|tf| (placed(&c.body.0, &[], tf).0, *tf)));
                }
            }
            out.push(l);
        }
        Ok((out, more))
    }

    /// The fine body of a group with a helix, the volume and area every level gives it, and a
    /// note when it joins only without the ridges.
    fn joined_fine(&self, op: crate::csg::BoolOp, g: &super::repeat::Group, r: &Resolved) -> Result<Option<(Mb, [f64; 2], Option<String>)>, FamilyError> {
        let make = |plain: bool| -> Result<Option<(Mb, [f64; 2])>, FamilyError> {
            let (each, more) = self.members(op, g, r, plain)?;
            Ok(joined(op, &each, &g.name)?.map(|m| {
                let sums = [(m.volume().abs() + more[0]).max(0.0), (m.area() + more[1]).max(0.0)];
                (m, sums)
            }))
        };
        match make(false) {
            Ok(m) => Ok(m.map(|(m, sums)| (m, sums, None))),
            Err(e) => {
                let note = format!("{}: its parts join only with plain rods in place of the ridges; volume and area allow for them", g.name);
                make(true).map(|m| m.map(|(m, sums)| (m, sums, Some(note)))).map_err(|_| e)
            }
        }
    }

    /// Body without the solids, cuts, symbols and nests that cannot be built, each reported.
    /// An error only when nothing is left to show.
    pub fn build_lenient(&self, r: &Resolved, lod: Lod) -> Result<(Built, Vec<Fault>), FamilyError> {
        let first = match self.build(r, lod) {
            Ok(b) => return Ok((b, vec![])),
            Err(e) => e,
        };
        let mut faults = vec![];
        let b = self.build_in(r, lod, Some(&mut faults), Cut::Measure)?;
        if b.mesh.triangles.is_empty() && b.plan.is_empty() {
            return Err(first);
        }
        Ok((b, faults))
    }

    /// What `build_lenient` leaves out, also when nothing is left to show.
    pub(super) fn faults(&self, r: &Resolved, lod: Lod) -> Result<Vec<Fault>, FamilyError> {
        let mut faults = vec![];
        self.build_in(r, lod, Some(&mut faults), Cut::Check)?;
        Ok(faults)
    }

    /// Whether the void `s` cuts the body `name` of this family.
    pub(super) fn cut_by(&self, s: &super::Solid, name: &str) -> bool {
        match &s.cuts {
            None => self.hosting != Hosting::Wall,
            Some(l) => l.iter().any(|t| {
                t == "all" || t == name || super::repeat::around(&self.ext.groups, name).iter().any(|g| &g.name == t)
            }),
        }
    }

    /// Whether the void `s` is meant for the wall that hosts the family: it says so or names nothing.
    pub fn opens_wall(&self, s: &super::Solid) -> bool {
        s.void && self.hosting == Hosting::Wall && s.cuts.as_ref().is_none_or(|l| l.iter().any(|t| t == HOST))
    }

    /// Whether a placed instance takes the void `s` out of its host. Only the word does it, so a
    /// family written without it leaves its host as it is.
    pub fn cuts_host(&self, s: &super::Solid) -> bool {
        s.void && self.hosting != Hosting::None && s.cuts.iter().flatten().any(|t| t == HOST)
    }

    /// Voids of an instance for its host, in component coordinates; hidden ones are left out.
    pub fn host_voids(&self, r: &Resolved, lod: Lod) -> Result<Vec<Mesh>, FamilyError> {
        self.meshes_of(r, lod, |s| self.cuts_host(s))
    }

    /// Whether the void `s` cuts anything of the family itself.
    fn cuts_bodies(&self, s: &super::Solid) -> bool {
        s.cuts.as_ref().map_or(self.hosting != Hosting::Wall, |l| l.iter().any(|t| t != HOST))
    }

    /// `faults`: bad members are reported there and left out, not refused. `cut`: what is
    /// worked out about the voids.
    pub(super) fn build_in(
        &self,
        r: &Resolved,
        lod: Lod,
        faults: Option<&mut Vec<Fault>>,
        cut: Cut,
    ) -> Result<Built, FamilyError> {
        // the organs of a plant share their leaf tones
        plant::Grove::shared(|| self.build_bodies(r, lod, faults, cut))
    }

    fn build_bodies(
        &self,
        r: &Resolved,
        lod: Lod,
        mut faults: Option<&mut Vec<Fault>>,
        cut: Cut,
    ) -> Result<Built, FamilyError> {
        let notes = NoteScope::open();
        let mut mesh = Mesh::default();
        let (mut volume, mut surface) = (0.0, 0.0);
        let mut bbox: Option<[V3; 2]> = None;
        let mut voids = vec![];
        // voids for the host end at its faces, not at the family's
        let mut for_host = vec![];
        // what a void takes from the counted bodies is measured on coarse meshes (cheap, the same
        // at every level); the display is cut at its own level
        let cutting = self.solids.iter().any(|s| s.void && self.cuts_bodies(s) && !r.hidden.contains(&s.name));
        let coarse = |s: &super::Solid, env: &Resolved, tf: &Tf| -> Option<Mb> {
            match lod {
                Lod::Coarse => None,
                _ => counted_shape(&s.shape, env, Lod::Coarse, &s.name).ok().map(|(m, _, o)| placed(&m, &o, tf).0),
            }
        };
        // bodies: (part index, mesh, coarse mesh when lod is not coarse, box, shown, counted, placement)
        let mut pieces: Vec<(u32, Mb, Option<Mb>, [V3; 2], bool, bool, Tf)> = vec![];
        // through holes reach past the bodies of this build
        let through = self.through_voids(r);
        if !self.holes.is_empty() || !self.body_threads.is_empty() {
            self.check_holes(r)?;
        }
        // voids: (mesh, coarse mesh, box, exact volume)
        let mut cuts: Vec<(Mb, Option<Mb>, [V3; 2], f64)> = vec![];
        // the solid each of `cuts` is a copy of, its index in `voids`, a plain mesh for a helix
        let mut cutters: Vec<(&super::Solid, usize, Option<Mb>)> = vec![];
        let (mut helix, mut said) = (false, Vec::<String>::new());
        let (mut parts, mut plan) = (vec![], vec![]);
        // open mesh pieces: (index in `parts`, positions, triangles)
        let mut open: Vec<(usize, Vec<V3>, Vec<[u32; 3]>)> = vec![];
        // groups that join their parts into one body, and the placed copies of each part
        let combos: Vec<&super::repeat::Group> = self.ext.groups.iter().filter(|g| g.op.is_some()).collect();
        let mut joins: Vec<Vec<Vec<(Mb, Tf)>>> = combos.iter().map(|g| g.parts.iter().map(|_| vec![]).collect()).collect();
        for s in &self.solids {
            let s = through.iter().find(|t| t.name == s.name).unwrap_or(s);
            if r.hidden.contains(&s.name) {
                continue;
            }
            go_on(&s.name)?;
            helix |= helix_of(&s.shape).is_some_and(|h| h.1.core.is_some());
            let made = self.copies_of(s, r, lod, cut == Cut::Plain).and_then(|c| {
                let n: usize = c.iter().map(|x| x.tfs.len()).sum();
                if !self.ext.stands_alone(&s.name, &s.pattern) && parts.len() + n > MAX_BUILT {
                    return Err(gerr(&s.name, format!("patterns make more than {MAX_BUILT} bodies")));
                }
                Ok(c)
            });
            let made = match (made, faults.as_mut()) {
                (Ok(x), _) => x,
                (Err(e), Some(f)) => {
                    f.push(Fault::of(&s.name, e));
                    continue;
                }
                (Err(e), None) => return Err(e),
            };
            'copies: for Copies { env, body, skin, bare, note, tfs, .. } in made {
            said.extend(note.filter(|n| !said.contains(n)));
            let (m0, v, outline0) = &*body;
            let v = *v;
            let r = &*env;
            for tf in tfs {
            let (m, outline) = placed(m0, outline0, &tf);
            crate::cancel::charge(m.tris.len());
            go_on(&s.name)?;
            // a bare tree has no foliage: the part stays, empty, with its plan outline
            if m.pos.is_empty() && matches!(s.shape, Shape::Plant { .. }) {
                if !s.void && s.vis & PLAN != 0 && s.vis & lod.bit() != 0 {
                    plan.extend(outline);
                }
                // the material belongs to the definition, so an empty organ keeps it
                parts.push(Part {
                    name: s.name.clone(),
                    material: s.material.as_ref().map(|m| r.material_name(m)).unwrap_or_default(),
                    color: r.own_color(s)?,
                    volume: 0.0,
                    void: s.void,
                    visible: false,
                    size: 0.0,
                });
                continue;
            }
            // an open (surface) mesh has no volume on its own; it still displays
            let surface_only = matches!(s.shape, Shape::Mesh { .. }) && !s.void && v == 0.0;
            if surface_only && !s.alt {
                open.push((parts.len(), m.pos.clone(), m.tris.clone()));
            }
            // shade, light and streak organs are tone skins over the crown and bark: no volume of their own
            let tone = !s.void && v == 0.0 && matches!(s.shape, Shape::Plant { organ, .. } if organ.is_tone());
            if !v.is_finite() || (v <= 0.0 && !surface_only && !tone) {
                let e = gerr(&s.name, "solid has no volume");
                match faults.as_mut() {
                    Some(f) => f.push(Fault::of(&s.name, e)),
                    None => return Err(e),
                }
                break 'copies;
            }
            if let Some((gi, pi)) = combos.iter().enumerate().find_map(|(gi, g)| g.parts.iter().position(|p| *p == s.name).map(|pi| (gi, pi))) {
                joins[gi][pi].push((m, tf));
                continue;
            }
            let visible = !s.void && s.vis & MODEL != 0 && s.vis & lod.bit() != 0;
            let b = bounds(&m);
            if s.void {
                // a void of a wall-hosted family cuts the wall unless it names bodies; one that
                // names only stand-ins of other bodies takes no volume
                let bodies = self.cuts_bodies(s);
                let weighs = bodies && (s.cuts.is_none() || self.solids.iter().any(|o| !o.void && !o.alt && self.cut_by(s, &o.name)));
                if weighs {
                    volume -= v;
                }
                voids.push((s.name.clone(), b, if weighs { v } else { 0.0 }, parts.len()));
                if self.cuts_host(s) && self.hosting != Hosting::Wall {
                    for_host.push(voids.len() - 1);
                }
                if bodies {
                    cutters.push((s, voids.len() - 1, bare.as_ref().map(|m| placed(m, &[], &tf).0)));
                    cuts.push((Mb { pos: m.pos.clone(), tris: m.tris.clone() }, coarse(s, r, &tf), b, v));
                }
            } else {
                if !s.alt {
                    volume += v;
                    surface += skin.unwrap_or_else(|| m.area());
                }
                bbox = Some(match bbox {
                    None => b,
                    Some(o) => [
                        v3(o[0].x.min(b[0].x), o[0].y.min(b[0].y), o[0].z.min(b[0].z)),
                        v3(o[1].x.max(b[1].x), o[1].y.max(b[1].y), o[1].z.max(b[1].z)),
                    ],
                });
                if s.vis & PLAN != 0 && s.vis & lod.bit() != 0 {
                    plan.extend(outline);
                }
            }
            let counted = !s.void && !s.alt && !surface_only && !tone;
            if visible || (cutting && counted) {
                let mc = if cutting && counted { coarse(s, r, &tf) } else { None };
                pieces.push((parts.len() as u32, Mb { pos: m.pos.clone(), tris: m.tris.clone() }, mc, b, visible, counted, tf));
            }
            let material = s.material.as_ref().map(|m| r.material_name(m)).unwrap_or_default();
            parts.push(Part {
                name: s.name.clone(),
                material,
                color: r.own_color(s)?,
                volume: v,
                void: s.void,
                visible,
                size: (b[1].x - b[0].x).max(b[1].y - b[0].y).max(b[1].z - b[0].z),
            });
            }
            }
        }
        for (g, each) in combos.iter().zip(&joins) {
            let turns = g.parts.iter().any(|p| self.solids.iter().any(|s| s.name == *p && helix_of(&s.shape).is_some()));
            // checks and the plain picture measure nothing, so they need no fine body
            let measured = turns && (matches!(cut, Cut::Measure | Cut::Show) || (cut == Cut::Screen && lod == Lod::Fine));
            let both = g.op.map(|op| -> Result<Option<(Mb, Option<[f64; 2]>)>, FamilyError> {
                if !measured {
                    return Ok(joined(op, each, &g.name)?.map(|m| (m, None)));
                }
                let Some((full, sums, note)) = self.joined_fine(op, g, r)? else { return Ok(None) };
                said.extend(note);
                if lod == Lod::Fine {
                    return Ok(Some((full, Some(sums))));
                }
                Ok(joined(op, each, &g.name)?.map(|m| (m, Some(sums))))
            });
            let (one, sums) = match (both, faults.as_mut()) {
                (Some(Ok(Some(m))), _) => m,
                (Some(Err(e)), Some(f)) => {
                    f.push(Fault::of(&g.name, e));
                    continue;
                }
                (Some(Err(e)), None) => return Err(e),
                _ => continue,
            };
            let of = |p: &String| self.solids.iter().find(|s| &s.name == p);
            let at = |bit: Vis| g.parts.iter().filter_map(of).any(|s| s.vis & bit != 0 && s.vis & lod.bit() != 0);
            let (visible, drawn) = (at(MODEL), at(PLAN));
            let v = sums.map_or_else(|| one.volume().abs(), |s| s[0]);
            let b = bounds(&one);
            volume += v;
            surface += sums.map_or_else(|| one.area(), |s| s[1]);
            bbox = Some(match bbox {
                None => b,
                Some(o) => [
                    v3(o[0].x.min(b[0].x), o[0].y.min(b[0].y), o[0].z.min(b[0].z)),
                    v3(o[1].x.max(b[1].x), o[1].y.max(b[1].y), o[1].z.max(b[1].z)),
                ],
            });
            if drawn {
                let around = hull(&one.pos.iter().map(|p| v2(p.x, p.y)).collect::<Vec<_>>());
                if around.len() >= 3 {
                    ring_edges(&around, &mut plan);
                }
            }
            let material = g.parts.first().and_then(of).and_then(|s| s.material.as_ref()).map(|m| r.material_name(m)).unwrap_or_default();
            pieces.push((parts.len() as u32, one, None, b, visible, true, Tf::ID));
            parts.push(Part {
                name: g.name.clone(),
                material,
                color: g.parts.first().and_then(of).map(|s| r.own_color(s)).transpose()?.flatten(),
                volume: v,
                void: false,
                visible,
                size: (b[1].x - b[0].x).max(b[1].y - b[0].y).max(b[1].z - b[0].z),
            });
        }
        // a void that names its bodies: copies that meet none of them take nothing, and one
        // of them has to meet one
        let mut lost: Vec<(&super::Solid, bool, bool)> = vec![];
        for (c, &(s, at, _)) in cuts.iter().zip(&cutters).filter(|(_, (s, ..))| s.cuts.is_some()) {
            let mut named = pieces.iter().filter(|p| self.cut_by(s, &parts[p.0 as usize].name)).peekable();
            let there = named.peek().is_some();
            let meets = named.any(|p| !apart(&c.2, &p.3));
            if !meets {
                volume += std::mem::take(&mut voids[at].2);
            }
            match lost.iter_mut().find(|l| std::ptr::eq(l.0, s)) {
                Some(l) => l.2 |= meets,
                None => lost.push((s, there, meets)),
            }
        }
        for (s, ..) in lost.into_iter().filter(|l| l.1 && !l.2) {
            let names = s.cuts.iter().flatten().filter(|n| *n != HOST).cloned().collect::<Vec<_>>().join(", ");
            let e = gerr(&s.name, format!("the void meets none of the bodies it cuts ({names}); check its place, z range and dir"));
            match faults.as_mut() {
                Some(f) => f.push(Fault { bbox, miss: true, ..Fault::of(&s.name, e) }),
                None => return Err(e),
            }
        }
        let mut work = memo::Work::default();
        // volume: what the voids take from the counted bodies, against what they hold
        let (mut taken, mut whole, mut held, mut sound) = (0.0, 0.0, 0.0, true);
        let mut met = vec![false; cuts.len()];
        if cutting && (cut != Cut::Check || volume <= 0.0) {
            for (fi, m, mc, b, _, counted, tf) in &pieces {
                if !*counted {
                    continue;
                }
                let body = mc.as_ref().unwrap_or(m);
                let hits: Vec<(usize, &Mb)> = cuts
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| !apart(&c.2, b) && self.cut_by(cutters[*i].0, &parts[*fi as usize].name))
                    .map(|(i, c)| (i, c.1.as_ref().unwrap_or(&c.0)))
                    .collect();
                hits.iter().for_each(|(i, _)| met[*i] = true);
                match subtract(body, tf, &hits.iter().map(|h| h.1).collect::<Vec<_>>(), &mut work) {
                    Some((_, removed)) => taken += removed,
                    None if hits.is_empty() => {}
                    None => sound = false,
                }
            }
            for (i, c) in cuts.iter().enumerate().filter(|(i, _)| met[*i]) {
                whole += c.1.as_ref().unwrap_or(&c.0).volume().abs();
                held += c.3;
            }
        }
        // a void that runs partly through empty space (a branch bore) takes only what the solids
        // hold; voids inside the solids keep their exact volume
        if sound && whole > 0.0 && taken / whole < 1.0 - 1e-6 {
            volume += held * (1.0 - (taken / whole).max(0.0));
        }
        let shown_cuts = matches!(cut, Cut::Show | Cut::Plain | Cut::Screen) && cutting && lod != Lod::Coarse;
        // plain rods cut in place of ridges, on work of their own
        let mut spare = memo::Work::default();
        let mut uncut: Vec<String> = vec![];
        let mut starts: Vec<usize> = vec![];
        for (fi, m, _, b, shown, _, tf) in pieces {
            if !shown {
                continue;
            }
            let holed = if shown_cuts {
                let hits: Vec<(usize, &Mb)> = cuts
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| !apart(&c.2, &b) && self.cut_by(cutters[*i].0, &parts[fi as usize].name))
                    .map(|(i, c)| (i, &c.0))
                    .collect();
                let full: Vec<&Mb> = hits.iter().map(|h| h.1).collect();
                let before = work.clone();
                let got = subtract(&m, &tf, &full, &mut work).map(|x| x.0);
                let got = if got.is_none() && hits.iter().any(|(i, _)| cutters[*i].2.is_some()) {
                    work = before;
                    let plain: Vec<&Mb> = hits.iter().map(|(i, m)| cutters[*i].2.as_ref().unwrap_or(m)).collect();
                    let got = subtract(&m, &tf, &plain, &mut spare).map(|x| x.0);
                    if got.is_some() {
                        said.push(format!("{}: its inner ridges are too many to cut, so its holes are drawn plain; the volume is that of the ridges", parts[fi as usize].name));
                    }
                    if got.is_none() {
                        uncut.push(parts[fi as usize].name.clone());
                    }
                    got
                } else {
                    if got.is_none() && !full.is_empty() {
                        uncut.push(parts[fi as usize].name.clone());
                    }
                    got
                };
                if got.is_none() && !hits.is_empty() {
                    note(&parts[fi as usize].name, NOT_CUT.to_string());
                }
                got
            } else {
                None
            };
            let (pos, tris) = match holed {
                Some(c) => (c.positions, c.triangles),
                None => (m.pos, m.tris),
            };
            let base = mesh.positions.len() as u32;
            mesh.positions.extend(pos);
            starts.push(mesh.triangles.len());
            for t in tris {
                mesh.triangles.push(t.map(|i| i + base));
                mesh.face_of.push(fi);
            }
        }
        // A model cut into open pieces (one per material) bounds a volume together when the
        // pieces close along their shared edges: the volume is then the sum of signed volumes.
        if open.len() > 1 {
            let (mut pos, mut tris) = (vec![], vec![]);
            for (_, p, t) in &open {
                let base = pos.len() as u32;
                pos.extend_from_slice(p);
                tris.extend(t.iter().map(|t| t.map(|i| i + base)));
            }
            let closed = super::meshbody::MeshBody::new(pos, tris)
                .map(|b| b.welded().closed())
                .unwrap_or(false);
            if closed {
                let signed: Vec<f64> = open
                    .iter()
                    .map(|(_, p, t)| Mb { pos: p.clone(), tris: t.clone() }.volume())
                    .collect();
                let total: f64 = signed.iter().sum();
                let sign = if total < 0.0 { -1.0 } else { 1.0 };
                volume += total.abs();
                for ((k, _, _), v) in open.iter().zip(&signed) {
                    parts[*k].volume = v * sign;
                }
            }
        }
        let bbox = bbox.unwrap_or([v3(0.0, 0.0, 0.0); 2]);
        let named: Vec<usize> = cutters.iter().filter(|c| c.0.cuts.is_some()).map(|c| c.1).collect();
        let mut kept = vec![];
        for (i, (name, b, v, k)) in voids.into_iter().enumerate() {
            // one that names its bodies may reach past them
            let named = named.contains(&i) || for_host.contains(&i);
            if self.hosting == Hosting::Wall && !named {
                continue;
            }
            if named || inside(&b, &bbox) {
                kept.push((name, v, k));
                continue;
            }
            // the axis it leaves by is the hint: mostly a wrong dir or a range of another axis
            let (p, q) = ([b[0].x, b[0].y, b[0].z, b[1].x, b[1].y, b[1].z], [bbox[0].x, bbox[0].y, bbox[0].z, bbox[1].x, bbox[1].y, bbox[1].z]);
            let ax = (0..3).max_by(|i, j| {
                let over = |k: usize| (q[k] - p[k]).max(p[k + 3] - q[k + 3]);
                over(*i).total_cmp(&over(*j))
            }).unwrap_or(0);
            let mm = |v: f64| (v * 1e4).round() / 10.0;
            let e = gerr(&name, format!(
                "void reaches outside the solids: along {} it runs {} to {} mm, the solids {} to {} mm; end it at their faces",
                ["x", "y", "z"][ax], mm(p[ax]), mm(p[ax + 3]), mm(q[ax]), mm(q[ax + 3])
            ));
            let Some(f) = faults.as_mut() else { return Err(e) };
            let miss = apart(&b, &bbox);
            f.push(Fault { bbox: Some(bbox), miss, ..Fault::of(&name, e) });
            volume += v;
            parts[k].volume = 0.0;
        }
        if volume < -1e-12 {
            let Some(f) = faults.as_mut() else {
                return Err(gerr(&self.name, "voids exceed the solids"));
            };
            kept.sort_by(|a, b| a.1.total_cmp(&b.1));
            while volume < -1e-12 {
                let Some((name, v, k)) = kept.pop() else { break };
                f.push(Fault::of(&name, gerr(&name, "void cuts away more than the solids hold")));
                volume += v;
                parts[k].volume = 0.0;
            }
            volume = volume.max(0.0);
        }
        for (k, sym) in self.symbols.iter().enumerate() {
            if sym.name.as_ref().is_some_and(|n| r.hidden.contains(n)) {
                continue;
            }
            if sym.vis & PLAN != 0 && sym.vis & lod.bit() != 0 {
                let chain = self.ext.chain(sym.name.as_deref().unwrap_or(""), &sym.pattern);
                let drawn = match chain.is_empty() {
                    true => symbol_lines(&sym.shape, r, lod, &mut plan),
                    false => symbol_copies(&sym.shape, &chain, r, lod).map(|l| plan.extend(l)),
                };
                if let Err(e) = drawn {
                    let Some(f) = faults.as_mut() else { return Err(e) };
                    f.push(Fault { symbol: Some(k), ..Fault::of("symbol", e) });
                }
            }
        }
        let mut b = Built {
            mesh,
            volume,
            surface,
            bbox,
            parts,
            plan,
            helix,
            notes: all_notes(notes.take(), said),
            uncut,
            starts,
        };
        self.ext.finish_build(r, lod, &mut b, faults, cut)?;
        // nested families are built in there and leave their notes with this build
        for x in notes.take() {
            if !b.notes.contains(&x) {
                b.notes.push(x);
            }
        }
        self.finish_motion(r, true, &mut b)?;
        Ok(b)
    }

    /// Void bodies (cuts) in component coordinates: what a wall-hosted family removes from its
    /// host. Hidden voids are left out, and on a wall those that cut only the family.
    pub fn void_meshes(&self, r: &Resolved, lod: Lod) -> Result<Vec<Mesh>, FamilyError> {
        self.meshes_of(r, lod, |s| s.void && (self.hosting != Hosting::Wall || self.opens_wall(s)))
    }

    fn meshes_of(&self, r: &Resolved, lod: Lod, take: impl Fn(&super::Solid) -> bool) -> Result<Vec<Mesh>, FamilyError> {
        let mut out = vec![];
        for s in self.solids.iter().filter(|s| take(s) && !r.hidden.contains(&s.name)) {
            for c in self.copies_of(s, r, lod, false)? {
                for tf in &c.tfs {
                    let (m, _) = placed(&c.body.0, &[], tf);
                    out.push(Mesh {
                        face_of: vec![0; m.tris.len()],
                        positions: m.pos,
                        triangles: m.tris,
                    });
                }
            }
        }
        Ok(out)
    }

    /// The places the copies of one solid stand in, with the values of each copy number.
    pub(super) fn placements_of<'r>(&self, s: &super::Solid, r: &'r Resolved, lod: Lod) -> Result<Vec<(Cow<'r, Resolved>, Vec<Tf>)>, FamilyError> {
        Ok(self.copies_of(s, r, lod, false)?.into_iter().map(|c| (c.env, c.tfs)).collect())
    }

    /// Diagonal of the box of the bodies, voids aside; what does not build is left out.
    pub(super) fn body_span(&self, r: &Resolved) -> Option<f64> {
        let mut all: Option<[V3; 2]> = None;
        for s in self.solids.iter().filter(|s| !s.void && !r.hidden.contains(&s.name)) {
            let Ok(made) = self.copies_of(s, r, Lod::Coarse, true) else { continue };
            for c in made {
                for tf in &c.tfs {
                    let (m, _) = placed(&c.body.0, &[], tf);
                    if m.pos.is_empty() {
                        continue;
                    }
                    let b = bounds(&m);
                    all = Some(match all {
                        None => b,
                        Some(o) => [
                            v3(o[0].x.min(b[0].x), o[0].y.min(b[0].y), o[0].z.min(b[0].z)),
                            v3(o[1].x.max(b[1].x), o[1].y.max(b[1].y), o[1].z.max(b[1].z)),
                        ],
                    });
                }
            }
        }
        all.map(|b| (b[1] - b[0]).len())
    }

    /// The bodies of one solid: a body for each copy number (one for all while no formula of the
    /// shape reads the number) and where it stands. `plain`: a helix without its ridges.
    fn copies_of<'r>(&self, s: &super::Solid, r: &'r Resolved, lod: Lod, plain: bool) -> Result<Vec<Copies<'r>>, FamilyError> {
        let chain = self.ext.chain(&s.name, &s.pattern);
        let mut read = vec![];
        s.shape_exprs().iter().for_each(|e| e.vars(&mut read));
        if let Shape::Extrude { profile: Profile::Letters(t), .. } = &s.shape {
            t.names(&mut read);
        }
        let varies = chain.counters().any(|c| read.contains(&c.0));
        let mut out: Vec<Copies> = vec![];
        let mut n = 0;
        for env in chain.copies(r).map_err(|m| gerr(&s.name, m))? {
            let (body, skin, bare, plain_rod, note) = match (out.last().filter(|_| !varies), helix_of(&s.shape)) {
                (Some(l), _) => (l.body.clone(), l.skin, l.bare.clone(), l.plain, None),
                (None, Some(hx)) => {
                    let (x, plan) = turned(hx, &env, lod, plain, &s.name)?;
                    let bare = (s.void && x.ridged && hx.1.core.is_some())
                        .then(|| turned(hx, &env, lod, true, &s.name).map(|x| Rc::new(x.0.m)))
                        .transpose()?;
                    (Rc::new((x.m, x.vol, plan)), Some(x.area), bare, !x.ridged, x.note)
                }
                (None, None) => (Rc::new(counted_shape(&s.shape, &env, lod, &s.name)?), None, None, false, None),
            };
            let tfs = placements(chain.patterns(), &env, &s.name)?;
            n += tfs.len();
            if n > MAX_PATTERN {
                return Err(gerr(&s.name, format!("makes more than {MAX_PATTERN} copies; each and the patterns multiply")));
            }
            out.push(Copies { env, body, skin, bare, plain: plain_rod, note, tfs });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod meet_tests {
    use super::*;

    fn circle(r: f64, n: usize) -> Vec<V2> {
        (0..n)
            .map(|i| {
                let a = i as f64 / n as f64 * std::f64::consts::TAU;
                v2(r * a.cos(), r * a.sin())
            })
            .collect()
    }

    #[test]
    fn long_outlines_are_compared_quickly() {
        let t = web_time::Instant::now();
        assert!(!meet(&circle(10.0, 100_000), &circle(5.0, 100_000)));
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
        assert!(meet(&circle(10.0, 1000), &circle(10.0, 1000)));
    }
}
