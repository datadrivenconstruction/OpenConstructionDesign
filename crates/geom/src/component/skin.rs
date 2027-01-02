// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Freeform skins of families on the exact surface kernel (`nurbs`): a loft through outlines of
//! any kind (optionally along a guide), a revolve about any axis, and either a closed body or a
//! sheet thickened in, out or both ways. Facets follow a chord tolerance per level of detail,
//! so a large round part gets as many as it needs and a small one stays cheap.

use super::{bbox_rect, gerr, num, prof, Lod, Mb};
use crate::component::expr::{ANGLE, LENGTH};
use crate::component::{Axis, Expr, FamilyError, Profile, Resolved, Side, SkinForm};
use crate::math::{v2, v3, V2, V3};
use crate::mesh::Mesh;
use crate::nurbs::{self, Curve, Surface, SurfaceMesh, TessTol};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

/// Tolerance of the drawn facets; the angle stays under the 25 degree crease of the shading,
/// so every level reads round.
fn draw_tol(lod: Lod) -> TessTol {
    let (chord, deg, max) = match lod {
        Lod::Coarse => (4e-3, 22.0, 64),
        Lod::Medium => (1e-3, 12.0, 160),
        Lod::Fine => (2.5e-4, 6.0, 320),
    };
    TessTol { chord, angle: f64::to_radians(deg), max_per_dir: max }
}

/// Tolerance of the volume mesh: one for every level, so the volume does not depend on it.
fn volume_tol(size: f64) -> TessTol {
    TessTol { chord: (size * 1e-5).max(1e-6), angle: 2f64.to_radians(), max_per_dir: 512 }
}

/// What the clauses ask of the skin, resolved to numbers.
struct Spec {
    /// Outlines are open (`open`): the skin is a sheet and needs a thickness.
    open: bool,
    /// Offsets of the two faces along the outward normal, metres.
    thick: Option<(f64, f64)>,
    /// Caps of a thick skin at the first and last outline.
    cap: [bool; 2],
}

/// Body of a loft or revolve with a [`crate::component::Skin`]: (mesh, volume, plan lines).
#[allow(clippy::too_many_arguments)]
pub(super) fn skin(
    form: &SkinForm,
    dir: Axis,
    open: bool,
    thick: Option<&Expr>,
    side: Side,
    cap: [bool; 2],
    r: &Resolved,
    lod: Lod,
    name: &str,
) -> Result<(Mb, f64, Vec<(V2, V2)>), FamilyError> {
    let t = thick.map(|e| num(e, r, LENGTH, name)).transpose()?;
    let thick = match t {
        None if open => return Err(gerr(name, "open outlines make a sheet: give its thickness, thick(t)")),
        None if cap != [false, false] => return Err(gerr(name, "cap() closes the end of a sheet: give thick(t) too")),
        None => None,
        Some(t) if !(t.is_finite() && t > 1e-6) => return Err(gerr(name, "thick(t) must be a positive length")),
        Some(t) => Some(match side {
            Side::Out => (0.0, t),
            Side::In => (0.0, -t),
            Side::Both => (-t / 2.0, t / 2.0),
        }),
    };
    let spec = Spec { open, thick, cap };
    let (surface, pappus) = match form {
        SkinForm::Loft { sections, at, guide, smooth, follow } => (loft(sections, at, guide.as_deref(), smooth.as_ref(), *follow, dir, open, r, name)?, None),
        SkinForm::Revolve { profile, axis, angle } => revolve(profile, axis, angle, dir, open, r, name)?,
    };
    let drawn = body(&surface, &draw_tol(lod), &spec, name)?;
    let mut m = Mb { pos: drawn.positions, tris: drawn.triangles };
    let mut plan = vec![];
    bbox_rect(&m, &mut plan);
    let vol = match (pappus, spec.thick) {
        (Some(v), None) => v,
        _ => {
            let (lo, hi) = bounds(surface.ctrl());
            let size = (hi - lo).len();
            body(&surface, &volume_tol(size), &spec, name)?.volume().abs()
        }
    };
    if m.volume() < 0.0 {
        m.flip();
    }
    Ok((m, vol, plan))
}

fn bounds(p: &[V3]) -> (V3, V3) {
    let mut lo = v3(f64::MAX, f64::MAX, f64::MAX);
    let mut hi = v3(f64::MIN, f64::MIN, f64::MIN);
    for q in p {
        lo = v3(lo.x.min(q.x), lo.y.min(q.y), lo.z.min(q.z));
        hi = v3(hi.x.max(q.x), hi.y.max(q.y), hi.z.max(q.z));
    }
    (lo, hi)
}

fn nerr(name: &str, what: &str, e: nurbs::NurbsError) -> FamilyError {
    gerr(name, format!("{what}: {e}"))
}

/// 2D outline of a profile: a circle stays exact, a formula outline is sampled and made smooth,
/// a rectangle or poly keeps its corners; open outlines keep the poly points as given.
enum Outline {
    Circle(V2, f64),
    Closed(Vec<V2>, bool),
    Open(Vec<V2>),
}

fn outline(p: &Profile, open: bool, r: &Resolved, name: &str) -> Result<Outline, FamilyError> {
    if matches!(p, Profile::Ring(_) | Profile::Frame(_)) {
        return Err(gerr(name, "a skin takes solid outlines; a ring or frame is a sheet: give thick(t) to one outline"));
    }
    if open {
        let Profile::Poly(v) = p else {
            return Err(gerr(name, "open outlines are poly(...) points"));
        };
        let mut pts = vec![];
        for q in v {
            pts.push(v2(num(&q[0], r, LENGTH, name)?, num(&q[1], r, LENGTH, name)?));
        }
        pts.dedup_by(|a, b| (*a - *b).len() < 1e-9);
        if pts.len() < 2 {
            return Err(gerr(name, "an open outline needs at least 2 distinct points"));
        }
        return Ok(Outline::Open(pts));
    }
    let pr = prof(p, r, 48, name)?;
    Ok(match pr.circle {
        Some((c, rad)) => Outline::Circle(c, rad),
        None => Outline::Closed(start_at_x(&pr.pts, pr.centroid), matches!(p, Profile::Curve(..))),
    })
}

/// The closed outline restarted where the ray from `c` along +x crosses it, so sections of
/// different kinds start at one angle and the loft does not twist.
fn start_at_x(pts: &[V2], c: V2) -> Vec<V2> {
    let n = pts.len();
    let mut best: Option<(usize, f64, V2)> = None;
    for i in 0..n {
        let (p, q) = (pts[i], pts[(i + 1) % n]);
        let (a, b) = (p.y - c.y, q.y - c.y);
        if (a > 0.0 && b > 0.0) || (a < 0.0 && b < 0.0) || a == b {
            continue;
        }
        let t = a / (a - b);
        let x = p.x + (q.x - p.x) * t;
        let nearer = match best {
            Some((_, bx, _)) => x < bx,
            None => true,
        };
        if x > c.x && nearer {
            best = Some((i, x, v2(x, c.y)));
        }
    }
    let Some((i, _, at)) = best else { return pts.to_vec() };
    let mut out = vec![at];
    for k in 1..=n {
        let q = pts[(i + k) % n];
        let last = out[out.len() - 1];
        if (q - at).len() > 1e-9 && (last - q).len() > 1e-9 {
            out.push(q);
        }
    }
    out
}

/// A closed outline as a curve: straight sides stay straight, a sampled smooth outline
/// becomes a cubic through its points.
fn closed_curve(pts3: &[V3], smooth: bool) -> Result<Curve, nurbs::NurbsError> {
    let mut v = pts3.to_vec();
    v.push(pts3[0]);
    if smooth {
        Curve::interpolate(&v, 3)
    } else {
        Curve::polyline(&v)
    }
}

/// Section plane of a loft: outline (u, v) at height w along `dir`, as in `Extrude`.
fn map(dir: Axis, q: V2, w: f64) -> V3 {
    match dir {
        Axis::Z => v3(q.x, q.y, w),
        Axis::X => v3(w, q.x, q.y),
        Axis::Y => v3(q.x, w, q.y),
    }
}

#[allow(clippy::too_many_arguments)]
fn loft(
    sections: &[Profile],
    at: &[Expr],
    guide: Option<&[[Expr; 3]]>,
    smooth: Option<&Expr>,
    follow: bool,
    dir: Axis,
    open: bool,
    r: &Resolved,
    name: &str,
) -> Result<Surface, FamilyError> {
    let l = |e: &Expr| num(e, r, LENGTH, name);
    let k = sections.len();
    // origin of each section: on the guide, or at its height on the axis
    let origins: Vec<V3> = match guide {
        Some(g) => {
            if g.len() != k {
                return Err(gerr(name, format!("path() needs one point per outline: {} points, {k} outlines", g.len())));
            }
            g.iter().map(|p| Ok(v3(l(&p[0])?, l(&p[1])?, l(&p[2])?))).collect::<Result<_, FamilyError>>()?
        }
        None => {
            if at.len() != k {
                return Err(gerr(name, format!("loft needs one height per outline: z() has {}, outlines {k}", at.len())));
            }
            let z = at.iter().map(l).collect::<Result<Vec<f64>, _>>()?;
            if z.windows(2).any(|w| w[1] - w[0] <= 1e-6) {
                return Err(gerr(name, format!("heights in z() must grow, got {z:?} m: give them rising, each above the one before")));
            }
            z.iter().map(|w| map(dir, v2(0.0, 0.0), *w)).collect()
        }
    };
    let mut len = vec![0.0];
    for w in origins.windows(2) {
        let d = (w[1] - w[0]).len();
        if d <= 1e-6 {
            return Err(gerr(name, "two outlines at one place: the path points must differ"));
        }
        len.push(len.last().copied().unwrap_or(0.0) + d);
    }
    let total = len[k - 1];
    let mut params: Vec<f64> = len.iter().map(|x| x / total).collect();
    params[0] = 0.0;
    params[k - 1] = 1.0;
    let degree = match smooth {
        None => 3,
        Some(e) => {
            let d = num(e, r, crate::component::expr::NUMBER, name)?;
            if !(1.0..=3.0).contains(&d) || d.fract() != 0.0 {
                return Err(gerr(name, "smooth(n): 1 straight between outlines, 2 or 3 curved"));
            }
            d as usize
        }
    };
    let (xa, ya, o) = (map(dir, v2(1.0, 0.0), 0.0), map(dir, v2(0.0, 1.0), 0.0), map(dir, v2(0.0, 0.0), 0.0));
    let (xa, ya) = (xa - o, ya - o);
    let axes = if follow { follow_axes(&origins, xa, ya) } else { vec![(xa, ya); k] };
    let mut curves = Vec::with_capacity(k);
    for ((p, org), (xa, ya)) in sections.iter().zip(&origins).zip(axes) {
        let pt = |q: V2| *org + xa * q.x + ya * q.y;
        let c = match outline(p, open, r, name)? {
            Outline::Circle(c, rad) => Curve::circle(pt(c), xa, ya, rad),
            Outline::Closed(pts, sm) => closed_curve(&pts.iter().map(|q| pt(*q)).collect::<Vec<_>>(), sm),
            Outline::Open(pts) => Curve::polyline(&pts.iter().map(|q| pt(*q)).collect::<Vec<_>>()),
        };
        curves.push(c.map_err(|e| nerr(name, "outline", e))?);
    }
    Ok(nurbs::loft_through(&curves, degree, &params).map_err(|e| nerr(name, "loft", e))?.surface)
}

/// Outline axes along a guide on a rotation-minimising frame: the first outline turns from
/// its plane square to the guide, each next one by the least turn between guide tangents.
fn follow_axes(o: &[V3], xa: V3, ya: V3) -> Vec<(V3, V3)> {
    let k = o.len();
    let tan = |i: usize| {
        let (a, b) = (o[i.saturating_sub(1)], o[(i + 1).min(k - 1)]);
        let (d0, d1) = ((o[i] - a).normalized(), (b - o[i]).normalized());
        match (i, i + 1 == k) {
            (0, _) => d1,
            (_, true) => d0,
            _ if (d0 + d1).len() < 1e-9 => d1,
            _ => (d0 + d1).normalized(),
        }
    };
    let mut t = tan(0);
    // a guide that starts against the outline plane: half a turn about x first
    let (plane, ya) = match xa.cross(ya).normalized() {
        n if n.dot(t) < -0.999_999 => (n * -1.0, ya * -1.0),
        n => (n, ya),
    };
    let mut f = (super::rotate_to(plane, t, xa), super::rotate_to(plane, t, ya));
    let mut out = vec![f];
    for i in 1..k {
        let ti = tan(i);
        f = (super::rotate_to(t, ti, f.0), super::rotate_to(t, ti, f.1));
        t = ti;
        out.push(f);
    }
    out
}

/// Revolved surface and, for a closed body, its exact volume (Pappus).
fn revolve(
    profile: &Profile,
    axis: &[Expr],
    angle: &Expr,
    dir: Axis,
    open: bool,
    r: &Resolved,
    name: &str,
) -> Result<(Surface, Option<f64>), FamilyError> {
    let l = |e: &Expr| num(e, r, LENGTH, name);
    let th = num(angle, r, ANGLE, name)?;
    if th.is_nan() || th <= 1e-9 || th > TAU + 1e-9 {
        return Err(gerr(name, format!("revolve angle must be in (0, 360deg], got {}deg", th.to_degrees())));
    }
    // origin, radial direction, direction of h, axis of turning
    let (o, e, h, turn) = if axis.len() == 6 {
        let o = v3(l(&axis[0])?, l(&axis[1])?, l(&axis[2])?);
        let d = v3(
            num(&axis[3], r, crate::component::expr::NUMBER, name)?,
            num(&axis[4], r, crate::component::expr::NUMBER, name)?,
            num(&axis[5], r, crate::component::expr::NUMBER, name)?,
        );
        if d.len().is_nan() || d.len() <= 1e-9 {
            return Err(gerr(name, "axis(x, y, z, dx, dy, dz): the direction must not be zero"));
        }
        let d = d.normalized();
        let up = if d.z.abs() > 0.9 { v3(1.0, 0.0, 0.0) } else { v3(0.0, 0.0, 1.0) };
        let e = (up - d * up.dot(d)).normalized();
        (o, e, d, d)
    } else {
        let (a, b) = (l(&axis[0])?, l(&axis[1])?);
        match dir {
            Axis::Z => (v3(a, b, 0.0), v3(1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0), v3(0.0, 0.0, 1.0)),
            Axis::X => (v3(0.0, a, b), v3(0.0, 1.0, 0.0), v3(1.0, 0.0, 0.0), v3(1.0, 0.0, 0.0)),
            Axis::Y => (v3(a, 0.0, b), v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, -1.0, 0.0)),
        }
    };
    let at = |q: V2| o + e * q.x + h * q.y;
    const CROSSES: &str = "revolve profile crosses the axis (r < 0)";
    let crosses = |pts: &[V2]| pts.iter().any(|q| q.x < -1e-9);
    let p3 = |pts: &[V2]| pts.iter().map(|q| at(*q)).collect::<Vec<V3>>();
    let (curve, pappus) = match outline(profile, open, r, name)? {
        Outline::Circle(c, rad) => {
            if c.x - rad < -1e-9 {
                return Err(gerr(name, CROSSES));
            }
            (Curve::circle(at(c), e, h, rad), Some(th * std::f64::consts::PI * rad * rad * c.x))
        }
        Outline::Closed(pts, sm) => {
            if crosses(&pts) {
                return Err(gerr(name, CROSSES));
            }
            let fine = prof(profile, r, 1024, name)?;
            (closed_curve(&p3(&pts), sm), Some(th * fine.area * fine.centroid.x))
        }
        Outline::Open(pts) => {
            if crosses(&pts) {
                return Err(gerr(name, CROSSES));
            }
            (Curve::polyline(&p3(&pts)), None)
        }
    };
    let curve = curve.map_err(|e| nerr(name, "profile", e))?;
    let s = nurbs::revolve(&curve, o, turn, th.min(TAU)).map_err(|e| nerr(name, "revolve", e))?;
    Ok((s, pappus))
}

/// Closed mesh of the skin at a tolerance: capped ends for a body, a thickened sheet
/// otherwise.
fn body(s: &Surface, tol: &TessTol, spec: &Spec, name: &str) -> Result<Mesh, FamilyError> {
    let mut sm = nurbs::tessellate(s, tol);
    if sm.mesh.triangles.is_empty() {
        return Err(gerr(name, "the surface has no area"));
    }
    orient_to_normals(&mut sm);
    let loops = boundary_loops(&sm.mesh.triangles).ok_or_else(|| gerr(name, "the surface edges do not form closed loops"))?;
    let (v0, v1) = s.domain_v();
    let tol_v = (v1 - v0) * 1e-9;
    let uv = &sm.uv;
    let on = |lp: &[u32], v: f64| lp.iter().all(|i| (uv[*i as usize][1] - v).abs() <= tol_v);
    let mut caps: Vec<Vec<u32>> = vec![];
    for (end, v) in [v0, v1].into_iter().enumerate() {
        if spec.cap[end] {
            let lp = loops.iter().find(|lp| on(lp, v)).ok_or_else(|| gerr(name, "cap() needs a closed outline at that end"))?;
            caps.push(lp.clone());
        }
    }
    let Some((a, b)) = spec.thick else {
        if spec.open {
            return Err(gerr(name, "open outlines make a sheet: give its thickness, thick(t)"));
        }
        let mut m = sm.mesh;
        for lp in &loops {
            cap_loop(&mut m, lp, None).ok_or_else(|| gerr(name, "an end outline cannot be closed"))?;
        }
        return Ok(m);
    };
    for lp in &caps {
        cap_loop(&mut sm.mesh, lp, Some(&mut sm.normals)).ok_or_else(|| gerr(name, "an end outline cannot be closed"))?;
    }
    // "out" is away from the middle of the skin: the convex side of a sheet, the outside of a tube
    let n = sm.mesh.positions.len().max(1) as f64;
    let c = sm.mesh.positions.iter().fold(v3(0.0, 0.0, 0.0), |s, p| s + *p) * (1.0 / n);
    let lean: f64 = sm.mesh.positions.iter().zip(&sm.normals).map(|(p, q)| q.map_or(0.0, |q| q.dot(*p - c))).sum();
    let sg = if lean < 0.0 { -1.0 } else { 1.0 };
    fold_check(s, &sm, a * sg, b * sg, name)?;
    let th = nurbs::thicken_between(&sm, a * sg, b * sg).map_err(|e| nerr(name, "thick", e))?;
    Ok(th.mesh)
}

/// Refuse a sheet whose offset face would fold over itself: an offset `d` along the normal
/// collapses where `d` reaches the bend radius `1/k` of a principal curvature on that side.
fn fold_check(s: &Surface, sm: &SurfaceMesh, a: f64, b: f64, name: &str) -> Result<(), FamilyError> {
    let mut worst: Option<(f64, f64, f64)> = None; // (d * k, d, radius)
    for (k, uv) in sm.uv.iter().enumerate() {
        let Some(nk) = sm.normals.get(k).copied().flatten() else { continue };
        let d = s.derivs2(uv[0], uv[1]);
        let (su, sv) = (d[1][0], d[0][1]);
        let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let det = e * g - f * f;
        let cr = su.cross(sv);
        if det <= 1e-18 * (e * g).max(1e-300) || cr.len() == 0.0 {
            continue; // pole or degenerate point: no curvature to read
        }
        let n = if cr.dot(nk) < 0.0 { cr * (-1.0 / cr.len()) } else { cr * (1.0 / cr.len()) };
        let (l, m, nn) = (d[2][0].dot(n), d[1][1].dot(n), d[0][2].dot(n));
        // det(II - k I) = 0: det k^2 - (E N - 2 F M + G L) k + (L N - M^2) = 0
        let (h, kk) = ((e * nn - 2.0 * f * m + g * l) / (2.0 * det), (l * nn - m * m) / det);
        let root = (h * h - kk).max(0.0).sqrt();
        for curv in [h + root, h - root] {
            for off in [a, b] {
                let x = off * curv;
                if x.is_finite() && worst.is_none_or(|w| x > w.0) {
                    worst = Some((x, off, 1.0 / curv.abs()));
                }
            }
        }
    }
    match worst {
        Some((x, d, r)) if x >= 1.0 - 1e-6 => Err(gerr(
            name,
            &format!(
                "thick(): the face offset {:.1} mm reaches the bend radius {:.1} mm on that side, so the sheet would cut itself; make it thinner than {:.1} mm there or offset the other side (side(out|in))",
                d.abs() * 1e3,
                r * 1e3,
                r * 1e3
            ),
        )),
        _ => Ok(()),
    }
}

/// Turn the triangles to agree with the surface normals (the parameter directions of a
/// surface do not say which side is out).
fn orient_to_normals(sm: &mut SurfaceMesh) {
    let mut s = 0.0;
    for t in &sm.mesh.triangles {
        let [a, b, c] = t.map(|i| sm.mesh.positions[i as usize]);
        let f = (b - a).cross(c - a);
        for i in t {
            if let Some(n) = sm.normals[*i as usize] {
                s += f.dot(n);
            }
        }
    }
    if s < 0.0 {
        for t in sm.mesh.triangles.iter_mut() {
            t.swap(1, 2);
        }
    }
}

/// Loops of edges that have no twin, each in the direction of its triangles; None when the
/// boundary is not a set of simple loops.
fn boundary_loops(tris: &[[u32; 3]]) -> Option<Vec<Vec<u32>>> {
    let directed: BTreeSet<(u32, u32)> = tris.iter().flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]).collect();
    let mut next: BTreeMap<u32, u32> = BTreeMap::new();
    for &(a, b) in &directed {
        if !directed.contains(&(b, a)) && next.insert(a, b).is_some() {
            return None;
        }
    }
    let mut loops = vec![];
    loop {
        let Some(start) = next.keys().next().copied() else { break };
        let mut lp = vec![start];
        let mut at = next.remove(&start)?;
        while at != start {
            lp.push(at);
            at = next.remove(&at)?;
        }
        loops.push(lp);
    }
    Some(loops)
}

/// Close a boundary loop with a flat cap (ear clipping in its best-fit plane), wound against
/// the loop so the mesh stays consistently oriented. With `normals`, the loop vertices take the
/// mitre of the side and cap normals, so a thickened cap keeps the full thickness on both faces.
/// Returns the cap normal.
fn cap_loop(m: &mut Mesh, lp: &[u32], normals: Option<&mut Vec<Option<V3>>>) -> Option<V3> {
    let rev: Vec<u32> = lp.iter().rev().copied().collect();
    let p: Vec<V3> = rev.iter().map(|i| m.positions[*i as usize]).collect();
    let mut nw = v3(0.0, 0.0, 0.0);
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        nw = nw + v3((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    if nw.len().is_nan() || nw.len() <= 1e-15 {
        return None;
    }
    let nw = nw.normalized();
    let ex = if nw.x.abs() < 0.9 { v3(1.0, 0.0, 0.0) } else { v3(0.0, 1.0, 0.0) };
    let u = (ex - nw * ex.dot(nw)).normalized();
    let w = nw.cross(u);
    let q: Vec<V2> = p.iter().map(|x| v2(x.dot(u), x.dot(w))).collect();
    // every triangle follows the reversed loop, flat ones too, so each cap edge meets its twin
    let mut sum = v3(0.0, 0.0, 0.0);
    for t in ear_clip(&q)? {
        let [a, b, c] = t.map(|k| rev[k]);
        let [pa, pb, pc] = [a, b, c].map(|i| m.positions[i as usize]);
        sum = sum + (pb - pa).cross(pc - pa);
        m.triangles.push([a, b, c]);
        m.face_of.push(0);
    }
    if sum.len() <= 1e-30 {
        return None;
    }
    let n = sum.normalized();
    if let Some(ns) = normals {
        for i in lp {
            let k = *i as usize;
            ns[k] = Some(match ns[k] {
                Some(s) if 1.0 + s.dot(n) > 0.2 => (s + n) * (1.0 / (1.0 + s.dot(n))),
                Some(s) => s,
                None => n,
            });
        }
    }
    Some(n)
}

/// Ear clipping that keeps every point: a point on a straight run is cut off as a flat ear, so
/// the cap shares each boundary vertex with the side and the mesh stays closed. Triangles are
/// in the order of `q` (clockwise or not); None for a crossing outline.
fn ear_clip(q: &[V2]) -> Option<Vec<[usize; 3]>> {
    let n = q.len();
    if n < 3 {
        return None;
    }
    let area: f64 = (0..n).map(|i| q[i].cross(q[(i + 1) % n])).sum::<f64>() / 2.0;
    let flip = area < 0.0;
    let mut idx: Vec<usize> = if flip { (0..n).rev().collect() } else { (0..n).collect() };
    let scale = q.iter().fold(0.0f64, |m, p| m.max(p.x.abs()).max(p.y.abs())).max(1e-9);
    let eps = 1e-12 * scale * scale;
    let cr = |a: V2, b: V2, c: V2| (b - a).cross(c - a);
    let mut out = Vec::with_capacity(n - 2);
    while idx.len() > 3 {
        let m = idx.len();
        let mut cut = None;
        for k in 0..m {
            let (a, b, c) = (q[idx[(k + m - 1) % m]], q[idx[k]], q[idx[(k + 1) % m]]);
            let turn = cr(a, b, c);
            if turn.abs() <= eps {
                // a straight point between its neighbours goes as a flat ear
                if (b - a).dot(c - b) >= 0.0 {
                    cut = Some(k);
                    break;
                }
                continue;
            }
            if turn < 0.0 {
                continue;
            }
            let inside = idx.iter().any(|&j| {
                let p = q[j];
                if (p - a).len() == 0.0 || (p - b).len() == 0.0 || (p - c).len() == 0.0 {
                    return false;
                }
                cr(a, b, p) > eps && cr(b, c, p) > eps && cr(c, a, p) > eps
            });
            if !inside {
                cut = Some(k);
                break;
            }
        }
        let k = cut?;
        let m = idx.len();
        out.push([idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]]);
        idx.remove(k);
    }
    out.push([idx[0], idx[1], idx[2]]);
    if flip {
        out.iter_mut().for_each(|t| t.swap(1, 2));
    }
    Some(out)
}
