// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls whose body is cut by half spaces, bounded or not: the cuts seen in the vertical plane
//! along the middle of the wall give the line of its top. The line is taken only when it encloses
//! the volume of the cut body; else the reason is returned and the wall keeps that body.

use super::*;

/// Every reason of this module starts so.
const KEPT: &str = "exact cut body kept";
const NOT_PRISM: Why = "exact cut body kept: it is not cut from an upright extrusion";
const PARTS: Why = "exact cut body kept: its parts stand at different heights";
const JOINED: Why = "exact cut body kept: half spaces are mixed with added or intersected solids";
const TILTED: Why = "exact cut body kept: the boundary of a cut is inclined";
const BELOW: Why = "exact cut body kept: a cut takes away more than the top";
const GONE: Why = "exact cut body kept: the cuts leave no height";
const VOLUME: Why = "exact cut body kept: no line of the top gives its volume";
const UNCUT: Why = "exact cut body kept: a cut could not be measured";
const MANY: Why = "exact cut body kept: too many cuts";
const BENT: Why = "exact cut body kept: the wall is not one straight piece";

const LEVELLED: Why = "wall top slopes across the wall, taken level across it with the same volume";
const JOINT: Why = "a cut at the end of a wall is left to the wall joints";
const GAP: Why = "the bodies of a wall leave a gap; without a layer for it the wall is solid there";
const SOLID: Why = "a solid cut out of a wall under a sloped top is not taken over";

/// No body at this height: a top line stays above the base (as the export writes it).
const HAIR: f64 = 1e-4;
/// A stretch shorter than this between two cuts is rounding of the file.
const SLIVER: f64 = 1e-4;
const MAX_EDGES: usize = 256;

type P2 = (f64, f64);

/// Whether a wall refused for `why` keeps its cut body.
pub(super) fn kept(why: &str) -> bool {
    why.starts_with(KEPT)
}

/// Axis, height and top of a wall read from its cuts.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Cut {
    pub a: P2,
    pub b: P2,
    pub height: f64,
    pub top: Option<Vec<P2>>,
    /// What the wall does not show exactly as the file does.
    pub notes: Vec<Why>,
}

/// One half space in world coordinates: a point, the normal of the removed side, the boundary.
type Half = (V3, V3, Option<Vec<V3>>, V3);

/// One body item: the operand the cuts start from, the half spaces (outermost first).
struct Item {
    base: u32,
    halves: Vec<u32>,
    solids: usize,
}

fn chain(rd: &Rd, mut id: u32) -> Result<Item, Why> {
    let (mut halves, mut solids, mut other) = (vec![], 0, false);
    for step in 0.. {
        if !matches!(rd.f.type_of(id), Some("IFCBOOLEANCLIPPINGRESULT" | "IFCBOOLEANRESULT")) {
            break;
        }
        if step >= MAX_EDGES {
            return Err(MANY);
        }
        let b = rd.ent(id, &[])?;
        let tool = Rd::reference(b, 2)?;
        let half = matches!(
            rd.f.type_of(tool),
            Some("IFCHALFSPACESOLID" | "IFCPOLYGONALBOUNDEDHALFSPACE" | "IFCBOXEDHALFSPACE")
        );
        match (Rd::arg(b, 0).as_enum(), half) {
            (Some("DIFFERENCE") | None, true) => halves.push(tool),
            (Some("DIFFERENCE") | None, false) => solids += 1,
            _ => other = true,
        }
        id = Rd::reference(b, 1)?;
    }
    if other && !halves.is_empty() {
        return Err(JOINED);
    }
    Ok(Item { base: id, halves, solids })
}

/// Upright extrusion with level ends: world plan rings, bottom, top; from a mesh when it is none.
fn prism(rd: &mut Rd, fr: &Frame, base: u32, m: &tess::Tri) -> Result<(Vec<Vec<P2>>, f64, f64), Why> {
    if rd.f.type_of(base) == Some("IFCEXTRUDEDAREASOLID") {
        let x = rd.ent(base, &[])?;
        let pos = fr.then(&rd.axis_placement(Rd::arg(x, 1))?);
        let d = pos.dir(rd.direction(Rd::arg(x, 2))?.ok_or(NOT_PRISM)?);
        let depth = bounded(Rd::arg(x, 3).as_f64().ok_or(NOT_PRISM)? * rd.scale)?;
        if d[2].abs() < 1.0 - 1e-9 || pos.z[2].abs() < 1.0 - 1e-9 {
            return Err(NOT_PRISM);
        }
        let rings = rd.profile_rings(Rd::reference(x, 0)?)?;
        let plan = |r: &Vec<V3>| -> Vec<P2> { r.iter().map(|p| pos.apply(*p)).map(|p| (p[0], p[1])).collect() };
        let (z0, z1) = (pos.o[2], pos.o[2] + d[2] * depth);
        return Ok((rings.iter().map(plan).collect(), z0.min(z1), z0.max(z1)));
    }
    fit::footprint(m).map_err(|_| NOT_PRISM)
}

fn volume(m: &tess::Tri) -> f64 {
    let o = m.p.first().copied().unwrap_or_default();
    let six: f64 = m
        .t
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| tess::sub(m.p[i as usize], o));
            dot(a, cross(b, c))
        })
        .sum();
    (six / 6.0).abs()
}

/// The part of `r` with `f` ≥ 0, `f` linear.
fn side(r: &[P2], f: impl Fn(P2) -> f64) -> Vec<P2> {
    let mut out = vec![];
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        let (fp, fq) = (f(p), f(q));
        if fp >= 0.0 {
            out.push(p);
        }
        if (fp >= 0.0) != (fq >= 0.0) {
            let t = fp / (fp - fq);
            out.push((p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t));
        }
    }
    out
}

/// Where the line second = `at` runs inside `r`: pairs of firsts, ascending.
fn runs(r: &[P2], at: f64) -> Vec<P2> {
    let mut x = vec![];
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        if (p.1 > at) != (q.1 > at) {
            x.push(p.0 + (q.0 - p.0) * (at - p.1) / (q.1 - p.1));
        }
    }
    x.sort_by(f64::total_cmp);
    x.chunks_exact(2).map(|c| (c[0], c[1])).collect()
}

/// What `h` removes in the plane along the wall: polygons (u, z) within `bx` = u0, u1, z0, z1.
/// `uv` takes a world point to the wall's own plan, `mid` is the place of the plane across it.
fn removed(h: &Half, uv: &dyn Fn(V3) -> P2, dir: V3, left: V3, a: P2, mid: f64, bx: [f64; 4]) -> Result<Vec<Vec<P2>>, Why> {
    let (o, n, ring, axis) = h;
    let all = [(bx[0], bx[2]), (bx[1], bx[2]), (bx[1], bx[3]), (bx[0], bx[3])];
    let shapes: Vec<Vec<P2>> = match ring {
        None => vec![all.to_vec()],
        Some(r) if axis[2].abs() > 1.0 - 1e-6 => {
            let plan: Vec<P2> = r.iter().map(|p| uv(*p)).collect();
            let rect = |(p, q): P2| vec![(p, bx[2]), (q, bx[2]), (q, bx[3]), (p, bx[3])];
            runs(&plan, mid).into_iter().map(rect).collect()
        }
        // a boundary drawn on the side of the wall
        Some(r) if dot(*axis, left).abs() > 1.0 - 1e-6 => {
            vec![r.iter().map(|p| (uv(*p).0, p[2])).collect()]
        }
        Some(_) => return Err(TILTED),
    };
    let at = add([a.0, a.1, 0.0], mul(left, mid));
    let (ku, c) = (dot(*n, dir), dot(*n, tess::sub(at, *o)));
    Ok(shapes
        .into_iter()
        .map(|s| {
            let s = side(&s, |p| p.0 - bx[0]);
            let s = side(&s, |p| bx[1] - p.0);
            let s = side(&s, |p| p.1 - bx[2]);
            let s = side(&s, |p| bx[3] - p.1);
            side(&s, |p| ku * p.0 + n[2] * p.1 + c)
        })
        .filter(|s| s.len() >= 3)
        .collect())
}

/// Height left at `u` of a wall between `z0` and `z1`.
fn left_at(gone: &[Vec<P2>], u: f64, z0: f64, z1: f64) -> Result<f64, Why> {
    const E: f64 = 1e-7;
    let spans: Vec<P2> = gone
        .iter()
        .flat_map(|r| runs(&r.iter().map(|p| (p.1, p.0)).collect::<Vec<_>>(), u))
        .collect();
    let mut top = z1;
    while let Some(s) = spans.iter().find(|s| s.0 < top - E && s.1 >= top - E) {
        top = s.0;
    }
    if top <= z0 + E {
        return Ok(0.0);
    }
    // whatever is left of the cuts lies inside the wall or at its base
    if spans.iter().any(|s| s.1 > z0 + 1e-6 && s.1 - s.0 > 1e-6 && s.0 < top - 1e-6) {
        return Err(BELOW);
    }
    Ok(top - z0)
}

/// Straight stretches of the height left between `u0` and `u1`: (u, h, u, h).
fn stretches(gone: &[Vec<P2>], u0: f64, u1: f64, z0: f64, z1: f64) -> Result<Vec<[f64; 4]>, Why> {
    let edges: Vec<(P2, P2)> = gone
        .iter()
        .flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])))
        .collect();
    if edges.len() > MAX_EDGES {
        return Err(MANY);
    }
    let mut us = vec![u0, u1];
    for (i, (p, q)) in edges.iter().enumerate() {
        us.push(p.0);
        for z in [z0, z1] {
            if (p.1 > z) != (q.1 > z) {
                us.push(p.0 + (q.0 - p.0) * (z - p.1) / (q.1 - p.1));
            }
        }
        for (r, s) in &edges[i + 1..] {
            let (d, e) = ((q.0 - p.0, q.1 - p.1), (s.0 - r.0, s.1 - r.1));
            let k = d.0 * e.1 - d.1 * e.0;
            if k.abs() > 1e-12 {
                let t = ((r.0 - p.0) * e.1 - (r.1 - p.1) * e.0) / k;
                if (0.0..=1.0).contains(&t) {
                    us.push(p.0 + d.0 * t);
                }
            }
        }
    }
    us.retain(|u| u.is_finite() && *u >= u0 && *u <= u1);
    us.sort_by(f64::total_cmp);
    let mut out: Vec<[f64; 4]> = vec![];
    let mut from = u0;
    for (k, &to) in us.iter().enumerate() {
        // the last stretch always ends at the end
        if to - from < SLIVER {
            // a rest at the end goes to the stretch before it
            if let Some(s) = out.last_mut().filter(|_| k + 1 == us.len()) {
                s[2] = to;
            }
            continue;
        }
        let w = to - from;
        let (p, q) = (left_at(gone, from + w * 0.25, z0, z1)?, left_at(gone, from + w * 0.75, z0, z1)?);
        let slope = (q - p) * 0.5;
        out.push([from, (p - slope).max(0.0), to, (q + slope).max(0.0)]);
        from = to;
    }
    Ok(out)
}

/// Drops points on a straight run, within `1e-7` m.
fn plain(line: Vec<P2>) -> Vec<P2> {
    let mut out: Vec<P2> = vec![];
    for p in line {
        while let [.., q, r] = out[..] {
            let on = if p.0 - q.0 > 1e-9 {
                (q.1 + (p.1 - q.1) * (r.0 - q.0) / (p.0 - q.0) - r.1).abs() < 1e-7 && r.0 - q.0 > 1e-9 && p.0 - r.0 > 1e-9
            } else {
                false
            };
            if !on {
                break;
            }
            out.pop();
        }
        if out.last().is_none_or(|r| (r.0 - p.0).abs() > 1e-9 || (r.1 - p.1).abs() > 1e-7) {
            out.push(p);
        }
    }
    out
}

/// The wall of `e` with the straight axis a→b (several pieces or an arc: `None`) read from the
/// half spaces that cut its body; `None` when none does.
pub(super) fn read(rd: &mut Rd, e: &Entity, fr: &Frame, axis: Option<(P2, P2)>) -> Result<Option<Cut>, Why> {
    let ids = rd.body_items(e)?;
    let items = ids.iter().map(|id| chain(rd, *id)).collect::<Result<Vec<_>, _>>()?;
    if items.iter().all(|i| i.halves.is_empty()) {
        return Ok(None);
    }
    let Some((a, b)) = axis else {
        // upright cuts at the ends of such a wall are its joints
        for h in items.iter().flat_map(|i| &i.halves) {
            let upright = rd.half_space(*h)?.is_some_and(|h| fr.dir(h.1)[2].abs() < 1e-6 && h.2.is_none());
            if !upright {
                return Err(BENT);
            }
        }
        return Ok(None);
    };
    let l = (b.0 - a.0).hypot(b.1 - a.1);
    let dir = [(b.0 - a.0) / l, (b.1 - a.1) / l, 0.0];
    let left = [-dir[1], dir[0], 0.0];
    let uv = |p: V3| {
        let r = [p[0] - a.0, p[1] - a.1, 0.0];
        (dot(r, dir), dot(r, left))
    };

    // the bodies: their plans, their volume after the cuts
    let mut halves: Vec<Vec<Half>> = vec![];
    let mut plans: Vec<Vec<Vec<P2>>> = vec![];
    let mut z: Option<P2> = None;
    let mut real = 0.0;
    for it in &items {
        let mut notes = vec![];
        let mut m = rd.item_mesh(it.base, 0, &mut notes)?;
        let world = if rd.f.type_of(it.base) == Some("IFCEXTRUDEDAREASOLID") {
            tess::Tri::default()
        } else {
            let mut w = m.clone();
            w.transform(fr);
            w
        };
        let (rings, z0, z1) = prism(rd, fr, it.base, &world)?;
        let (w0, w1) = *z.get_or_insert((z0, z1));
        if (w0 - z0).abs() > 1e-6 || (w1 - z1).abs() > 1e-6 {
            return Err(PARTS);
        }
        plans.push(rings.iter().map(|r| r.iter().map(|p| uv([p.0, p.1, 0.0])).collect()).collect());
        let mut own = vec![];
        for h in it.halves.iter().rev() {
            if !rd.half_space_cut(*h, &mut m, &mut notes)? {
                return Err(UNCUT);
            }
            let Some((o, n, ring)) = rd.half_space(*h)? else { return Err(UNCUT) };
            let (ring, up) = match ring {
                Some((f, r)) => {
                    let f = fr.then(&f);
                    (Some(r.iter().map(|p| f.apply([p.0, p.1, 0.0])).collect()), f.z)
                }
                None => (None, [0.0, 0.0, 1.0]),
            };
            own.push((fr.apply(o), fr.dir(n), ring, up));
        }
        if !notes.is_empty() {
            return Err(UNCUT);
        }
        halves.push(own);
        real += volume(&m);
    }
    let (z0, z1) = z.ok_or(NOT_PRISM)?;

    // the plane along the middle of the wall, and the item it runs in
    let faces: Vec<P2> = plans
        .iter()
        .filter_map(|r| r.first())
        .map(|r| r.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |s, p| (s.0.min(p.1), s.1.max(p.1))))
        .collect();
    let (v0, v1) = faces.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |s, p| (s.0.min(p.0), s.1.max(p.1)));
    let (centre, thick) = ((v0 + v1) / 2.0, v1 - v0);
    let within = |r: &[Vec<P2>], v: f64| {
        let x = runs(r.first()?, v);
        Some((x.first()?.0, x.last()?.1))
    };
    // two bodies may meet at the middle or leave a gap there: beside it, then inside each body
    let (k, mid, (u0, u1)) = [centre, centre + 1e-6, centre - 1e-6]
        .into_iter()
        .chain(faces.iter().map(|f| (f.0 + f.1) / 2.0))
        .find_map(|v| plans.iter().enumerate().find_map(|(k, r)| Some((k, v, within(r, v)?))))
        .ok_or(NOT_PRISM)?;
    let bx = [u0.min(0.0) - 1.0, u1.max(l) + 1.0, z0 - 1.0, z1 + 1.0];
    let mut gone = vec![];
    let mut tilt = 0.0f64;
    for h in &halves[k] {
        gone.extend(removed(h, &uv, dir, left, a, mid, bx)?);
        if h.1[2].abs() > 1e-6 {
            tilt = tilt.max((dot(h.1, left) / h.1[2]).abs());
        }
    }
    let mut runs_left = stretches(&gone, u0, u1, z0, z1)?;
    let none = |s: &[f64; 4]| s[1] <= 1e-6 && s[3] <= 1e-6;
    let first = runs_left.iter().position(|s| !none(s)).ok_or(GONE)?;
    let last = runs_left.iter().rposition(|s| !none(s)).ok_or(GONE)?;
    if runs_left[first..=last].iter().any(none) {
        return Err(BELOW);
    }
    let (from, to) = (first > 0, last + 1 < runs_left.len());
    runs_left = runs_left[first..=last].to_vec();
    let mut line: Vec<P2> = runs_left.iter().flat_map(|s| [(s[0], s[1]), (s[2], s[3])]).collect();
    let (s, t) = (line[0], line[line.len() - 1]);

    // the volume under the line against that of the body
    let under = |line: &[P2]| {
        let (mut plan_area, mut mine) = (0.0, 0.0);
        for rings in &plans {
            for (i, r) in rings.iter().enumerate() {
                let mut r = r.clone();
                if from {
                    r = side(&r, |p| p.0 - s.0);
                }
                if to {
                    r = side(&r, |p| t.0 - p.0);
                }
                if r.len() < 3 {
                    continue;
                }
                let ring: Vec<ddc_geom::V2> = r.iter().map(|p| ddc_geom::v2(p.0, p.1)).collect();
                let sign = if i == 0 { 1.0 } else { -1.0 };
                let (o, x) = (ddc_geom::v2(0.0, 0.0), ddc_geom::v2(1.0, 0.0));
                // a clockwise ring counts the same
                mine += sign * ddc_geom::top::integral(&ring, o, x, line).abs();
                plan_area += sign * ddc_geom::poly::area(&ring).abs();
            }
        }
        (plan_area, mine)
    };
    let (plan_area, mine) = under(&line);
    if !(plan_area > 1e-9 && real > 1e-9) {
        return Err(GONE);
    }
    let mut notes = vec![];
    let off = (real - mine) / plan_area;
    let differs = |v: f64| (real - v).abs() > 1e-4 * real + 1e-6;
    if differs(mine) {
        // a slope across the wall that a level edge cuts off: at most half the wall wide
        if off.abs() > tilt * thick / 2.0 + 1e-9 {
            return Err(VOLUME);
        }
        for p in &mut line {
            p.1 = (p.1 + off).clamp(0.0, z1 - z0);
        }
        // a height held at the base or at the uncut top leaves a part of the shift out
        if differs(under(&line).1) {
            return Err(VOLUME);
        }
    }
    if tilt > 1e-6 {
        notes.push(LEVELLED);
    }
    let mut bands = faces.clone();
    bands.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut far = v0;
    for f in &bands {
        if f.0 > far + 1e-4 && !notes.contains(&GAP) {
            notes.push(GAP);
        }
        far = far.max(f.1);
    }
    if items.iter().any(|i| i.solids > 0) {
        notes.push(SOLID);
    }

    // a cut well inside an end shortens the axis; a short one is the joint with another wall
    let reach = thick.max(0.3);
    let (mut c, mut d) = (0.0, l);
    if from && s.0 > 1e-6 {
        if s.0 > reach {
            c = s.0;
        } else if s.1 > HAIR {
            notes.push(JOINT);
        }
    }
    if to && t.0 < l - 1e-6 {
        if l - t.0 > reach {
            d = t.0;
        } else if t.1 > HAIR && !notes.contains(&JOINT) {
            notes.push(JOINT);
        }
    }
    if d - c < 0.01 {
        return Err(GONE);
    }
    // the outer slopes run on to the ends of the axis
    let on = |p: P2, q: P2, u: f64| {
        let k = if (q.0 - p.0).abs() > 1e-9 { (q.1 - p.1) / (q.0 - p.0) } else { 0.0 };
        (u, (p.1 + k * (u - p.0)).clamp(0.0, z1 - z0))
    };
    if line[0].0 > c + 1e-9 {
        line.insert(0, on(line[0], line[1], c));
    }
    let n = line.len();
    if line[n - 1].0 < d - 1e-9 {
        line.push(on(line[n - 1], line[n - 2], d));
    }
    let mut line = plain(line.into_iter().map(|p| (snap(p.0 - c), snap(p.1.max(HAIR)))).collect());
    let len = d - c;
    // a top level past an end of the axis needs no point there
    while line.len() > 2 && line[1].0 < 1e-9 && (line[0].1 - line[1].1).abs() < 1e-7 {
        line.remove(0);
    }
    while line.len() > 2 && line[line.len() - 2].0 > len - 1e-9 && (line[line.len() - 1].1 - line[line.len() - 2].1).abs() < 1e-7 {
        line.pop();
    }
    let height = line.iter().map(|p| p.1).fold(0.0, f64::max);
    let level = line.iter().all(|p| (p.1 - height).abs() < 1e-7);
    let end = |u: f64| (snap(a.0 + dir[0] * u), snap(a.1 + dir[1] * u));
    Ok(Some(Cut {
        a: if c > 0.0 { end(c) } else { a },
        b: if d < l { end(d) } else { b },
        height,
        top: (!level && line.len() >= 2).then_some(line),
        notes,
    }))
}
