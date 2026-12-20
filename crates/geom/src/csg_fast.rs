// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Closed-form booleans for common cases, tried before the general planar path.
//!
//! Through hole: a right prism (two parallel caps, every other face parallel to the axis) minus
//! a right prism along the same axis that passes through both caps and stays clear of the side
//! faces. The result is the target's section with the tool's section as one more hole: side walls
//! per section segment, caps triangulated, every face keeping the tag of the face it lies in.
//! Anything else returns `None` and the caller takes the general path.

use crate::csg::{Body, Poly};
use crate::gsolid::{cap, chain_directed, nest};
use crate::math::{v2, V2, V3};

/// Side or cap of a right prism along `d`.
struct Prism {
    lo: f64,
    hi: f64,
    /// Section segments at mid height, material on the left, with the side face tag.
    segs: Vec<(V2, V2, u32)>,
    cap_lo: u32,
    cap_hi: u32,
}

struct Frame {
    u: V3,
    v: V3,
    d: V3,
}

impl Frame {
    fn new(d: V3) -> Frame {
        let a = if d.x.abs() < 0.9 { V3 { x: 1.0, y: 0.0, z: 0.0 } } else { V3 { x: 0.0, y: 1.0, z: 0.0 } };
        let u = (a - d * a.dot(d)).normalized();
        Frame { u, v: d.cross(u), d }
    }
    fn to2(&self, p: V3) -> V2 {
        v2(p.dot(self.u), p.dot(self.v))
    }
    fn to3(&self, p: V2, h: f64) -> V3 {
        self.u * p.x + self.v * p.y + self.d * h
    }
}

/// Axis of a right prism body: the normal of one of its first faces that every face is
/// parallel or perpendicular to.
fn axis(b: &Body, tol: f64) -> Option<V3> {
    let ok = |d: V3| {
        b.polys.iter().all(|p| {
            let c = p.plane.n.dot(d).abs();
            c < tol || (1.0 - c) < tol
        })
    };
    b.polys.iter().take(8).map(|p| p.plane.n).find(|&d| ok(d))
}

fn prism(b: &Body, f: &Frame, tol: f64) -> Option<Prism> {
    let ang = 1e-9;
    let h = |p: V3| p.dot(f.d);
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for p in &b.polys {
        for q in &p.pts {
            lo = lo.min(h(*q));
            hi = hi.max(h(*q));
        }
    }
    if !(hi - lo > 2.0 * tol) {
        return None;
    }
    let (mut cap_lo, mut cap_hi) = (None, None);
    let mid = 0.5 * (lo + hi);
    let mut segs = vec![];
    for p in &b.polys {
        let c = p.plane.n.dot(f.d);
        if c.abs() > 1.0 - ang {
            let at = h(p.pts[0]);
            let (slot, want) = if c > 0.0 { (&mut cap_hi, hi) } else { (&mut cap_lo, lo) };
            if (at - want).abs() > tol || p.pts.iter().any(|q| (h(*q) - at).abs() > tol) {
                return None;
            }
            match slot {
                None => *slot = Some(p.tag),
                Some(t) if *t == p.tag => {}
                _ => return None,
            }
            continue;
        }
        if c.abs() > ang {
            return None;
        }
        // a side face spans the full height; its cut at mid height is one segment
        let (a, z) = p.pts.iter().fold((f64::MAX, f64::MIN), |s, q| (s.0.min(h(*q)), s.1.max(h(*q))));
        if (a - lo).abs() > tol || (z - hi).abs() > tol {
            return None;
        }
        let mut cut = vec![];
        for i in 0..p.pts.len() {
            let (x, y) = (p.pts[i], p.pts[(i + 1) % p.pts.len()]);
            let (sx, sy) = (h(x) - mid, h(y) - mid);
            if (sx < 0.0) != (sy < 0.0) {
                cut.push(f.to2(x + (y - x) * (sx / (sx - sy))));
            }
        }
        if cut.len() != 2 {
            return None;
        }
        // walk with the material on the left: direction d x n
        let t = f.to2(f.d.cross(p.plane.n));
        let (s, e) = if (cut[1] - cut[0]).dot(t) >= 0.0 { (cut[0], cut[1]) } else { (cut[1], cut[0]) };
        segs.push((s, e, p.tag));
    }
    Some(Prism {
        lo,
        hi,
        segs,
        cap_lo: cap_lo?,
        cap_hi: cap_hi?,
    })
}

fn seg_dist(a: V2, b: V2, p: V2) -> f64 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t - p).len()
}

fn crosses(a: V2, b: V2, c: V2, d: V2) -> bool {
    let o = |p: V2, q: V2, r: V2| (q - p).cross(r - p);
    (o(a, b, c) > 0.0) != (o(a, b, d) > 0.0) && (o(c, d, a) > 0.0) != (o(c, d, b) > 0.0)
}

/// Winding number of the section at `p`.
fn winding(segs: &[(V2, V2, u32)], p: V2) -> i32 {
    let mut w = 0;
    for (a, b, _) in segs {
        if a.y <= p.y {
            if b.y > p.y && (*b - *a).cross(p - *a) > 0.0 {
                w += 1;
            }
        } else if b.y <= p.y && (*b - *a).cross(p - *a) < 0.0 {
            w -= 1;
        }
    }
    w
}

/// `target - tool` when the tool is a through hole of the target, else `None`.
pub fn through_hole(target: &Body, tool: &Body, tol: f64) -> Option<Body> {
    if target.polys.len() < 5 || tool.polys.len() < 5 || tol.is_finite() {
        return None;
    }
    let d = axis(tool, 1e-12)?;
    if axis(target, 1e-12).is_none() {
        return None;
    }
    let f = Frame::new(d);
    let a = prism(target, &f, tol)?;
    let t = prism(tool, &f, tol)?;
    if !(t.lo < a.lo - tol && t.hi > a.hi + tol) {
        return None;
    }
    // the tool's section lies inside material and clear of every side face
    for (p, q, _) in &t.segs {
        if winding(&a.segs, *p) != 1 {
            return None;
        }
        for (r, s, _) in &a.segs {
            if crosses(*p, *q, *r, *s) || seg_dist(*r, *s, *p) <= tol || seg_dist(*p, *q, *r) <= tol {
                return None;
            }
        }
    }
    if a.segs.iter().any(|(p, _, _)| winding(&t.segs, *p) != 0) {
        return None;
    }
    let mut segs = a.segs;
    segs.extend(t.segs.iter().map(|(p, q, g)| (*q, *p, *g)));
    let mut polys = vec![];
    for (p, q, g) in &segs {
        let quad = vec![f.to3(*p, a.lo), f.to3(*q, a.lo), f.to3(*q, a.hi), f.to3(*p, a.hi)];
        polys.push(Poly::new(quad, *g)?);
    }
    let rings = chain_directed(&segs.iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), tol);
    for (outer, holes) in nest(rings) {
        let mut all: Vec<V2> = outer.clone();
        for h in &holes {
            all.extend(h.iter().copied());
        }
        for tri in cap(&outer, &holes) {
            let [i, j, k] = tri.map(|i| all[i]);
            polys.push(Poly::new(vec![f.to3(i, a.hi), f.to3(j, a.hi), f.to3(k, a.hi)], a.cap_hi)?);
            polys.push(Poly::new(vec![f.to3(k, a.lo), f.to3(j, a.lo), f.to3(i, a.lo)], a.cap_lo)?);
        }
    }
    let out = Body { polys };
    let want = target.volume() - (t.segs.iter().map(|(p, q, _)| p.cross(*q)).sum::<f64>() / 2.0) * (a.hi - a.lo);
    ((out.volume() - want).abs() <= 1e-9 * want.abs().max(1e-300)).then_some(out)
}
