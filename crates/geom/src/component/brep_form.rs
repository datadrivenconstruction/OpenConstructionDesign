// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an exact exchange writer needs for each family body: its extrusion or revolution with
//! true arcs, and the voids that cut it as round holes (cylinders and cones) or straight
//! prismatic pockets. A body or a void without such a form is named with the reason.

use super::outline::Item;
use super::{bounds, num, prof, Lod, Tf, ANGLE, LENGTH};
use super::super::{Axis, Family, Profile, Resolved, Shape, Solid, MODEL};
use crate::gsolid::{Frame, Section};
use crate::math::{v2, v3, V2, V3};
use crate::mesh::Mesh;
use crate::profile::BulgeRing;
use std::f64::consts::{PI, TAU};

#[derive(Clone, Debug, PartialEq)]
pub enum Base {
    /// `profile` from `start` to `end` along the local z of `at`.
    Extrusion { profile: Section, start: f64, end: f64, at: Frame },
    /// `profile` turned by `angle` about the local axis through the origin along `axis`.
    Revolution { profile: Section, axis: V2, angle: f64, at: Frame },
}

#[derive(Clone, Debug, PartialEq)]
pub enum CutTool {
    /// Round about the local z axis: (z, radius) pairs, z ascending, radius linear between them.
    Round(Vec<(f64, f64)>),
    /// Straight prism along the local z axis.
    Prism { section: Section, z: [f64; 2] },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cutter {
    pub name: String,
    pub at: Frame,
    pub tool: CutTool,
}

#[derive(Clone, Debug)]
pub struct Drilled {
    pub base: Base,
    pub cuts: Vec<Cutter>,
    /// The body before any cut, in component coordinates.
    pub uncut: Mesh,
}

/// One body: its index in `Built::parts`, and its exact description or why there is none.
#[derive(Clone, Debug)]
pub struct BrepForm {
    pub part: u32,
    pub form: Result<Drilled, &'static str>,
}

fn arc_to(pts: &mut Vec<V2>, bulges: &mut Vec<f64>, centre: V2, sweep: f64) {
    let Some(&from) = pts.last() else { return };
    let n = (sweep.abs() / PI - 1e-9).ceil().max(1.0) as usize;
    let step = sweep / n as f64;
    let d = from - centre;
    for k in 1..=n {
        let (s, c) = (step * k as f64).sin_cos();
        if let Some(b) = bulges.last_mut() {
            *b = (step / 4.0).tan();
        }
        pts.push(centre + v2(d.x * c - d.y * s, d.x * s + d.y * c));
        bulges.push(0.0);
    }
}

fn circle(c: V2, r: f64) -> BulgeRing {
    BulgeRing { pts: vec![c + v2(r, 0.0), c - v2(r, 0.0)], bulges: vec![1.0, 1.0] }
}

/// A line of points, arcs and rounded corners as a ring; None for a curve through points.
fn line_ring(items: &[Item<2>], r: &Resolved, name: &str) -> Option<BulgeRing> {
    struct W {
        pts: Vec<V2>,
        bulges: Vec<f64>,
        /// Corner radius of each point, and whether an arc starts or ends there.
        rad: Vec<f64>,
    }
    fn walk(w: &mut W, items: &[Item<2>], r: &Resolved, name: &str) -> Option<()> {
        let l = |e: &super::Expr| num(e, r, LENGTH, name).ok();
        for it in items {
            match it {
                Item::At(p) => {
                    let q = v2(l(&p[0])?, l(&p[1])?);
                    w.pts.push(q);
                    w.bulges.push(0.0);
                    w.rad.push(0.0);
                }
                Item::Corner(p, radius) => {
                    let q = v2(l(&p[0])?, l(&p[1])?);
                    w.pts.push(q);
                    w.bulges.push(0.0);
                    w.rad.push(l(radius)?.max(0.0));
                }
                Item::Arc([a, c1, c2], _, _) => {
                    let a = num(a, r, ANGLE, name).ok()?;
                    let c = v2(l(c1)?, l(c2)?);
                    if a.abs() > 1e-9 {
                        arc_to(&mut w.pts, &mut w.bulges, c, a);
                        w.rad.resize(w.pts.len(), 0.0);
                    }
                }
                Item::Via(m, e) => {
                    let p = *w.pts.last()?;
                    let (m, e) = (v2(l(&m[0])?, l(&m[1])?), v2(l(&e[0])?, l(&e[1])?));
                    let (u, v) = (m - p, e - p);
                    let k = u.cross(v);
                    if k.abs() < 1e-9 * u.len() * v.len().max(1e-9) || k.abs() < 1e-14 {
                        w.pts.push(e);
                        w.bulges.push(0.0);
                    } else {
                        let c = p + v2(v.y * u.dot(u) - u.y * v.dot(v), u.x * v.dot(v) - v.x * u.dot(u)) * (0.5 / k);
                        let (a, b) = (p - c, e - c);
                        let ccw = a.cross(b).atan2(a.dot(b)).rem_euclid(TAU);
                        arc_to(&mut w.pts, &mut w.bulges, c, if k > 0.0 { ccw } else { ccw - TAU });
                        *w.pts.last_mut()? = e;
                    }
                    w.rad.resize(w.pts.len(), 0.0);
                }
                Item::Each(i, n, v) => {
                    let q = num(n, r, super::NUMBER, name).ok()?;
                    let mut env = r.clone();
                    for k in 0..q.round().max(0.0) as usize {
                        env.nums.insert(i.clone(), super::super::expr::q(k as f64, super::NUMBER));
                        walk(w, v, &env, name)?;
                    }
                }
                Item::Smooth(_) => return None,
            }
        }
        Some(())
    }
    let mut w = W { pts: vec![], bulges: vec![], rad: vec![] };
    walk(&mut w, items, r, name)?;
    // the same point twice in a row is one point; the later edge stays
    let mut k = 0;
    while k < w.pts.len() && w.pts.len() > 1 {
        let j = (k + 1) % w.pts.len();
        if (w.pts[k] - w.pts[j]).len() < 1e-9 {
            w.rad[j] = w.rad[j].max(w.rad[k]);
            w.pts.remove(k);
            w.bulges.remove(k);
            w.rad.remove(k);
        } else {
            k += 1;
        }
    }
    let n = w.pts.len();
    if n < 2 {
        return None;
    }
    let (mut pts, mut bulges) = (vec![], vec![]);
    for k in 0..n {
        let p = w.pts[k];
        let mut sharp = true;
        if w.rad[k] > 0.0 && n >= 3 {
            let (prev, next) = ((k + n - 1) % n, (k + 1) % n);
            // a rounded corner between an arc and a side has no simple tangent arc here
            if w.bulges[prev] != 0.0 || w.bulges[k] != 0.0 {
                return None;
            }
            let unit = |d: V2| d * (1.0 / d.len().max(1e-12));
            let (u, v) = (unit(w.pts[prev] - p), unit(w.pts[next] - p));
            let half = u.dot(v).clamp(-1.0, 1.0).acos() / 2.0;
            if half < PI / 2.0 - 1e-6 && half > 1e-6 {
                let take = w.rad[k] / half.tan();
                let sweep = PI - 2.0 * half;
                let turn = if u.cross(v) < 0.0 { 1.0 } else { -1.0 };
                pts.push(p + u * take);
                bulges.push(turn * (sweep / 4.0).tan());
                pts.push(p + v * take);
                bulges.push(0.0);
                sharp = false;
            }
        }
        if sharp {
            pts.push(p);
            bulges.push(w.bulges[k]);
        }
    }
    let mut k = 0;
    while k < pts.len() && pts.len() > 2 {
        if (pts[k] - pts[(k + 1) % pts.len()]).len() < 1e-9 {
            pts.remove(k);
            bulges.remove(k);
        } else {
            k += 1;
        }
    }
    Some(BulgeRing { pts, bulges })
}

/// A profile with its arcs kept; None for letters and formula or free curves.
fn section(p: &Profile, r: &Resolved, name: &str) -> Option<Section> {
    let l = |e: &super::Expr| num(e, r, LENGTH, name).ok();
    let plain = |pts: Vec<V2>| BulgeRing::from_polygon(pts);
    match p {
        Profile::Circle(a) => {
            let (c, rad) = (v2(l(&a[0])?, l(&a[1])?), l(&a[2])?);
            (rad > 1e-9).then(|| Section { outer: circle(c, rad), holes: vec![] })
        }
        Profile::Ring(a) => {
            let (c, a, b) = (v2(l(&a[0])?, l(&a[1])?), l(&a[2])?, l(&a[3])?);
            let (ro, ri) = (a.max(b), a.min(b));
            (ri > 1e-9 && ro - ri > 1e-9).then(|| Section { outer: circle(c, ro), holes: vec![circle(c, ri)] })
        }
        Profile::Line(items) => Some(Section { outer: line_ring(items, r, name)?, holes: vec![] }),
        Profile::Rect(_) | Profile::Poly(_) | Profile::Frame(_) => {
            let q = prof(p, r, 4, name).ok()?;
            let holes = if q.hole.is_empty() { vec![] } else { vec![plain(q.hole.clone())] };
            Some(Section { outer: plain(q.pts.clone()), holes })
        }
        Profile::Curve(..) | Profile::Letters(_) => None,
    }
}

/// A frame in component coordinates from one in the body's own, placed by `tf`.
fn frame(o: V3, x: V3, z: V3, tf: &Tf) -> Frame {
    let m = |v: V3| tf.p3(v) - tf.p3(v3(0.0, 0.0, 0.0));
    let (x, z) = (m(x), m(z));
    Frame { o: tf.p3(o), x, y: z.cross(x), z }
}

const EX: V3 = v3(1.0, 0.0, 0.0);
const EY: V3 = v3(0.0, 1.0, 0.0);
const EZ: V3 = v3(0.0, 0.0, 1.0);

/// Frame and z range of a prism along `dir` from `a` to `b`; local (x, y) are the profile's.
fn prism(dir: Axis, a: f64, b: f64, tf: &Tf) -> (Frame, [f64; 2]) {
    let o = v3(0.0, 0.0, 0.0);
    match dir {
        Axis::Z => (frame(o, EX, EZ, tf), [a, b]),
        Axis::X => (frame(o, EY, EX, tf), [a, b]),
        // (x, z) is left-handed about +y, so the local z runs towards -y
        Axis::Y => (frame(o, EX, EY * -1.0, tf), [-b, -a]),
    }
}

/// Frame whose z is the line along `dir` through (c1, c2), z = the coordinate along it.
fn line(dir: Axis, c1: f64, c2: f64, tf: &Tf) -> Frame {
    match dir {
        Axis::Z => frame(v3(c1, c2, 0.0), EX, EZ, tf),
        Axis::X => frame(v3(0.0, c1, c2), EY, EX, tf),
        Axis::Y => frame(v3(c1, 0.0, c2), EX, EY, tf),
    }
}

fn span(range: &[super::Expr; 2], r: &Resolved, name: &str) -> Option<[f64; 2]> {
    let (a, b) = (num(&range[0], r, LENGTH, name).ok()?, num(&range[1], r, LENGTH, name).ok()?);
    let (a, b) = (a.min(b), a.max(b));
    (b - a > 1e-9).then_some([a, b])
}

fn base(sh: &Shape, r: &Resolved, tf: &Tf, name: &str) -> Result<Base, &'static str> {
    match sh {
        Shape::Extrude { profile, dir, range } => {
            let profile = section(profile, r, name).ok_or("its outline has a curve with no exact form")?;
            let [a, b] = span(range, r, name).ok_or("it has no depth")?;
            let (at, [start, end]) = prism(*dir, a, b, tf);
            Ok(Base::Extrusion { profile, start, end, at })
        }
        Shape::Revolve { profile, axis, angle, dir, skin: None } => {
            let profile = section(profile, r, name).ok_or("its outline has a curve with no exact form")?;
            let l = |e: &super::Expr| num(e, r, LENGTH, name).ok();
            let (Some(ax), Some(ay), Ok(th)) = (l(&axis[0]), l(&axis[1]), num(angle, r, ANGLE, name)) else {
                return Err("its axis or angle cannot be worked out");
            };
            let at = match dir {
                Axis::Z => frame(v3(ax, ay, 0.0), EX, EY * -1.0, tf),
                Axis::X => frame(v3(0.0, ax, ay), EY, EZ * -1.0, tf),
                Axis::Y => frame(v3(ax, 0.0, ay), EX, EZ, tf),
            };
            let axis = v2(0.0, if *dir == Axis::Y { -1.0 } else { 1.0 });
            Ok(Base::Revolution { profile, axis, angle: th.min(TAU), at })
        }
        Shape::Sweep { .. } => Err("a sweep is written from its facets"),
        Shape::Blend { .. } | Shape::Loft { .. } => Err("lofted, rounded and shelled bodies are written from their facets"),
        _ => Err("this kind of body has no exact form"),
    }
}

/// (h, radius) of a revolved (radius, h) outline that is a solid body about its axis.
fn meridian(pts: &[V2]) -> Option<Vec<(f64, f64)>> {
    let n = pts.len();
    let on: Vec<usize> = (0..n).filter(|&i| pts[i].x.abs() < 1e-9).collect();
    let [i, j] = on[..] else { return None };
    // the side of the outline that does not run along the axis
    let (from, to) = if (i + 1) % n == j { (j, i) } else if (j + 1) % n == i { (i, j) } else { return None };
    let mut out: Vec<(f64, f64)> = vec![];
    let mut k = from;
    loop {
        out.push((pts[k].y, pts[k].x));
        if k == to {
            break;
        }
        k = (k + 1) % n;
    }
    if out.first()?.0 > out.last()?.0 {
        out.reverse();
    }
    // the end caps lie on the axis: the radius starts and ends where the cap meets the side
    if out.len() > 2 && out[0].1 < 1e-9 && (out[1].0 - out[0].0).abs() < 1e-9 {
        out.remove(0);
    }
    let m = out.len();
    if m > 2 && out[m - 1].1 < 1e-9 && (out[m - 1].0 - out[m - 2].0).abs() < 1e-9 {
        out.pop();
    }
    let mono = out.windows(2).all(|w| w[1].0 >= w[0].0 - 1e-9);
    (mono && out.len() >= 2 && out[out.len() - 1].0 - out[0].0 > 1e-9).then_some(out)
}

fn cutter(sh: &Shape, r: &Resolved, tf: &Tf, name: &str) -> Result<(Frame, CutTool), &'static str> {
    let l = |e: &super::Expr| num(e, r, LENGTH, name).ok();
    let round = |a: &[super::Expr; 3]| -> Option<(f64, f64, f64)> { Some((l(&a[0])?, l(&a[1])?, l(&a[2])?)).filter(|c| c.2 > 1e-9) };
    match sh {
        Shape::Extrude { profile, dir, range } => {
            let [a, b] = span(range, r, name).ok_or("a void with no depth")?;
            if let Profile::Circle(c) = profile {
                let (c1, c2, rad) = round(c).ok_or("a void with no radius")?;
                return Ok((line(*dir, c1, c2, tf), CutTool::Round(vec![(a, rad), (b, rad)])));
            }
            let section = section(profile, r, name).ok_or("a void outline with no exact form")?;
            if !section.holes.is_empty() {
                return Err("a ring-shaped void leaves a core");
            }
            let (at, z) = prism(*dir, a, b, tf);
            Ok((at, CutTool::Prism { section, z }))
        }
        Shape::Blend { bottom: Profile::Circle(p), top: Profile::Circle(q), range, dir } => {
            let [a, b] = span(range, r, name).ok_or("a void with no depth")?;
            let ((c1, c2, r0), (d1, d2, r1)) = (round(p).ok_or("a void with no radius")?, round(q).ok_or("a void with no radius")?);
            if (c1 - d1).hypot(c2 - d2) > 1e-9 {
                return Err("a slanted cone void");
            }
            Ok((line(*dir, c1, c2, tf), CutTool::Round(vec![(a, r0), (b, r1)])))
        }
        Shape::Revolve { profile, axis, angle, dir, skin: None } => {
            let full = num(angle, r, ANGLE, name).is_ok_and(|a| a >= TAU - 1e-9);
            let s = section(profile, r, name).filter(|s| full && s.holes.is_empty() && s.outer.bulges.iter().all(|b| *b == 0.0));
            let m = s.and_then(|s| meridian(&s.outer.pts)).ok_or("a turned void that is not a plain bore or countersink")?;
            let (c1, c2) = (l(&axis[0]).ok_or("a void without an axis")?, l(&axis[1]).ok_or("a void without an axis")?);
            Ok((line(*dir, c1, c2, tf), CutTool::Round(m)))
        }
        _ => Err("a void of a kind with no exact form"),
    }
}

fn overlap(a: &[V3; 2], b: &[V3; 2]) -> bool {
    let e = 1e-9;
    a[0].x < b[1].x - e && a[0].y < b[1].y - e && a[0].z < b[1].z - e && a[1].x > b[0].x + e && a[1].y > b[0].y + e && a[1].z > b[0].z + e
}

struct Placed<'a> {
    solid: &'a Solid,
    part: u32,
    form: Result<(Base, Mesh), &'static str>,
    cut: Result<(Frame, CutTool), &'static str>,
    bounds: [V3; 2],
}

impl Family {
    /// The bodies shown in 3D at `lod`, in the order of `Built::parts`, each as an extrusion or
    /// revolution with the voids that cut it, or with the reason it has no exact form.
    /// Component coordinates. None when the family does not build.
    pub fn brep_forms(&self, r: &Resolved, lod: Lod) -> Option<Vec<BrepForm>> {
        let joined = self.ext.groups.iter().any(|g| g.op.is_some());
        let mut bodies: Vec<Placed> = vec![];
        let mut voids: Vec<Placed> = vec![];
        let mut part = 0u32;
        for s in &self.solids {
            if r.hidden.contains(&s.name) {
                continue;
            }
            let shown = s.vis & MODEL != 0 && s.vis & lod.bit() != 0;
            if s.void && !self.cuts_bodies(s) {
                part += self.copies_of(s, r, lod, false).ok()?.iter().map(|c| c.tfs.len() as u32).sum::<u32>();
                continue;
            }
            for c in self.copies_of(s, r, lod, false).ok()? {
                for tf in &c.tfs {
                    let at = part;
                    part += 1;
                    if !s.void && !shown {
                        continue;
                    }
                    let placed = super::placed(&c.body.0, &[], tf).0;
                    let bounds = bounds(&placed);
                    let none = Err("");
                    let turned = || tf.mirrored().then_some("a mirrored copy");
                    let mut item = Placed { solid: s, part: at, form: Err(""), cut: none, bounds };
                    if s.void {
                        item.cut = match turned() {
                            // a mirrored round or prism is still one, but its frame is left-handed
                            Some(e) => Err(e),
                            None => cutter(&s.shape, &c.env, tf, &s.name),
                        };
                        voids.push(item);
                    } else {
                        item.form = match turned() {
                            Some(e) => Err(e),
                            None => base(&s.shape, &c.env, tf, &s.name).map(|b| {
                                let uncut = Mesh { face_of: vec![0; placed.tris.len()], positions: placed.pos, triangles: placed.tris };
                                (b, uncut)
                            }),
                        };
                        bodies.push(item);
                    }
                }
            }
        }
        let cutting = lod != Lod::Coarse;
        Some(
            bodies
                .into_iter()
                .map(|b| {
                    let form = if joined {
                        Err("bodies joined by a group are written from their facets")
                    } else {
                        b.form.and_then(|(base, uncut)| {
                            let mut cuts = vec![];
                            for v in voids.iter().filter(|v| cutting && overlap(&v.bounds, &b.bounds) && self.cut_by(v.solid, &b.solid.name)) {
                                let (at, tool) = v.cut.clone()?;
                                cuts.push(Cutter { name: v.solid.name.clone(), at, tool });
                            }
                            Ok(Drilled { base, cuts, uncut })
                        })
                    };
                    BrepForm { part: b.part, form }
                })
                .collect(),
        )
    }
}
