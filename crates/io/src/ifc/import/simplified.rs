// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Compares every native wall with its body in the file: a wall that came in with clearly more or
//! less volume has lost a part of its shape, and the report names it.

use super::tess::{sub, Tri};
use super::*;

/// Share of the volume that may differ between the ends: rounding, small joints of layers.
const SHARE: f64 = 0.01;
/// The same for an arc wall or a wall of several pieces, whose joints cannot be told apart.
const SHARE_WHOLE: f64 = 0.15;
/// Walls named one by one; the rest are counted.
const NAMED: usize = 50;

/// Adds one warning per simplified wall. Runs after the openings: a body may have them cut or not.
pub(super) fn note(rd: &mut Rd, pl: &mut Plan, walls: &HashMap<u32, (Vec<usize>, Frame, f64)>) {
    let mut holes: HashMap<usize, Vec<&POpening>> = HashMap::new();
    for o in &pl.openings {
        holes.entry(o.wall).or_default().push(o);
    }
    let mut ids: Vec<u32> = walls.keys().copied().collect();
    ids.sort_unstable();
    let f = rd.f;
    let (mut lines, mut more) = (vec![], 0);
    for id in ids {
        let Some(e) = f.get(id) else { continue };
        let parts: Vec<(&PWall, &[&POpening])> = walls[&id]
            .0
            .iter()
            .map(|w| (&pl.walls[*w], holes.get(w).map_or(&[][..], |v| v.as_slice())))
            .collect();
        if plain(rd, e, &parts) {
            continue;
        }
        let found = match parts.as_slice() {
            [(w, holes)] if w.bulge == 0.0 => straight(rd, pl, e, w, holes),
            _ => whole(rd, pl, e, &parts),
        };
        let Ok(Some(what)) = found else { continue };
        if lines.len() == NAMED {
            more += 1;
            continue;
        }
        let name = Rd::arg(e, 2).as_str().unwrap_or_default();
        lines.push(format!("#{id} {name}: the shape of the wall is simplified: {what}; check it"));
    }
    if more > 0 {
        lines.push(format!("the shape of {more} more walls is simplified; check them"));
    }
    pl.report.warnings.extend(lines);
}

/// One upright extrusion of a wall footprint as long as the axis: nothing to lose.
fn plain(rd: &mut Rd, e: &Entity, parts: &[(&PWall, &[&POpening])]) -> bool {
    let [(w, _)] = parts else { return false };
    let one = match rd.body_items(e).as_deref() {
        Ok(&[id]) => rd.f.type_of(id) == Some("IFCEXTRUDEDAREASOLID"),
        _ => false,
    };
    if !one || w.bulge != 0.0 {
        return false;
    }
    let (Ok((p, q, wide)), Ok(fr)) = (extruded_axis(rd, e), rd.product_frame(e)) else { return false };
    let (u0, u1) = along(w.a, w.b, &[fr.apply(p), fr.apply(q)]);
    u0.abs() <= wide && (u1 - axis_len(w)).abs() <= wide
}

fn straight(rd: &mut Rd, pl: &Plan, e: &Entity, w: &PWall, holes: &[&POpening]) -> Result<Option<String>, Why> {
    let l = axis_len(w);
    let (a, b) = ([w.a.0, w.a.1, 0.0], [w.b.0, w.b.1, 0.0]);
    let d = mul(sub(b, a), 1.0 / l);
    let (mut meshes, notes) = bodies(rd, e)?;
    if let Some(v) = unread(&notes, holes.is_empty()) {
        return Ok(v);
    }
    let spans = layer_spans(&meshes, a, d);
    if spans.is_empty() {
        return Ok(None);
    }
    let fold = |f: fn(f64, f64) -> f64, v: fn(&Span) -> f64| spans.iter().map(v).reduce(f).unwrap_or(0.0);
    // between the joints of every layer; a short part, a pilaster say, is no layer
    let inner = spans
        .iter()
        .filter(|s| s.both.1 - s.both.0 >= l / 2.0)
        .map(|s| s.both)
        .reduce(|r, s| (r.0.max(s.0), r.1.min(s.1)));
    let u = inner.unwrap_or_else(|| (fold(f64::min, |s| s.both.0), fold(f64::max, |s| s.both.1)));
    let u = (u.0.max(0.0), u.1.min(l));
    let wide = width(w, &meshes);
    if u.1 - u.0 > 0.05 && wide > 1e-6 {
        let mut body = 0.0;
        for m in &mut meshes {
            m.clip(add(a, mul(d, u.0)), mul(d, -1.0));
            m.clip(add(a, mul(d, u.1)), d);
            if !m.is_empty() {
                let Some(v) = closed_volume(m) else { return Ok(None) };
                body += v;
            }
        }
        let face = match &w.top {
            Some(t) => ddc_geom::top::area_under(t, u.0, u.1, 0.0, 1e6),
            None => (u.1 - u.0) * w.height,
        };
        let open: f64 = holes
            .iter()
            .map(|o| ((o.along + o.width).min(u.1) - o.along.max(u.0)).max(0.0) * o.height)
            .sum();
        if let Some(face) = off(body, face, open, wide, SHARE) {
            return Ok(Some(by_volume(face * layers(pl, w), body)));
        }
    }
    let ends = (fold(f64::min, |s| s.any.0), fold(f64::max, |s| s.any.1));
    let gap = [(w.a, ends.0), (w.b, ends.1 - l)]
        .into_iter()
        .filter(|(p, by)| by.abs() > wide && !meets(pl, w, *p))
        .map(|(_, by)| by.abs())
        .fold(0.0, f64::max);
    Ok((gap > 0.0).then(|| format!("an end of its body is {gap:.2} m away from the end of its axis")))
}

/// An arc wall or a wall in several pieces: only its whole volume.
fn whole(rd: &mut Rd, pl: &Plan, e: &Entity, parts: &[(&PWall, &[&POpening])]) -> Result<Option<String>, Why> {
    let segs: Vec<_> = parts.iter().map(|(w, _)| (w.a, w.b, w.bulge)).collect();
    let (lo, hi) = offsets(&segs, &rd.body_world(e)?);
    let (meshes, notes) = bodies(rd, e)?;
    if let Some(v) = unread(&notes, parts.iter().all(|p| p.1.is_empty())) {
        return Ok(v);
    }
    let mut body = 0.0;
    for m in &meshes {
        let Some(v) = closed_volume(m) else { return Ok(None) };
        body += v;
    }
    let (mut face, mut open) = (0.0, 0.0);
    for (w, holes) in parts {
        face += match &w.top {
            Some(t) => ddc_geom::top::area_under(t, 0.0, axis_len(w), 0.0, 1e6),
            // the middle of the body, which an arc axis on a face does not run along
            None => (axis_len(w) - 4.0 * w.bulge.atan() * (lo + hi) / 2.0) * w.height,
        };
        open += holes.iter().map(|o| o.width * o.height).sum::<f64>();
    }
    let thick = parts.first().map_or(0.0, |p| layers(pl, p.0));
    Ok(off(body, face, open, hi - lo, SHARE_WHOLE).map(|face| by_volume(face * thick, body)))
}

/// Face of the native wall when `body` holds clearly another volume, with its openings and
/// without them.
fn off(body: f64, face: f64, open: f64, wide: f64, share: f64) -> Option<f64> {
    let by = |f: f64| (f * wide - body).abs();
    let near = if by(face) < by(face - open) { face } else { face - open };
    (body > 1e-9 && by(near) > share * face * wide).then_some(near)
}

fn by_volume(native: f64, body: f64) -> String {
    let by = (native / body - 1.0) * 100.0;
    // a leaning wall or one with a pilaster may keep its volume all the same
    if !by.is_finite() || by.abs() < 1.0 {
        return "a part of its body is lost".into();
    }
    let more = if by > 0.0 { "more" } else { "less" };
    format!("it has about {:.0} % {more} volume than in the file", by.abs())
}

fn layers(pl: &Plan, w: &PWall) -> f64 {
    pl.types[w.wall_type].layers.iter().map(|l| l.1).sum()
}

/// Whether another wall of the level stands at `p`, an end of `w`.
fn meets(pl: &Plan, w: &PWall, p: (f64, f64)) -> bool {
    pl.walls.iter().any(|o| {
        if std::ptr::eq(o, w) || o.level != w.level {
            return false;
        }
        let (dx, dy) = (o.b.0 - o.a.0, o.b.1 - o.a.1);
        let l2 = dx * dx + dy * dy;
        let t = (((p.0 - o.a.0) * dx + (p.1 - o.a.1) * dy) / l2.max(1e-12)).clamp(0.0, 1.0);
        let far = (p.0 - o.a.0 - t * dx).hypot(p.1 - o.a.1 - t * dy);
        // an arc stands off its chord by half the chord times the bulge
        far <= layers(pl, o) + 0.05 + l2.sqrt() / 2.0 * o.bulge.abs()
    })
}

/// Meshes of the body in the plan's coordinates, and what the mesher left out.
fn bodies(rd: &mut Rd, e: &Entity) -> Result<(Vec<Tri>, Vec<Why>), Why> {
    let fr = rd.product_frame(e)?;
    let (mut out, mut notes) = (vec![], vec![]);
    for item in rd.body_items(e)? {
        match rd.item_mesh(item, 0, &mut notes) {
            Ok(mut m) if !m.is_empty() => {
                m.transform(&fr);
                out.push(m);
            }
            Ok(_) => {}
            Err(w) if tess::is_curve_only(w) => {}
            Err(w) => return Err(w),
        }
    }
    Ok((out, notes))
}

/// The verdict on a body the mesher could not build: `None` when it could.
fn unread(notes: &[Why], no_openings: bool) -> Option<Option<String>> {
    // the failed cut may be an opening that did come in; an intersection is the side view the
    // top was read from
    let lost = no_openings && notes.contains(&"boolean difference not cut");
    (!notes.is_empty()).then(|| lost.then(|| "a cut of its body could not be read".into()))
}

/// Stretch of a layer along the axis: `any` of its two sides, and `both` of them, which leaves
/// out the mitres.
struct Span {
    any: (f64, f64),
    both: (f64, f64),
}

const NONE: (f64, f64) = (f64::INFINITY, f64::NEG_INFINITY);

fn wider(r: (f64, f64), u: f64) -> (f64, f64) {
    (r.0.min(u), r.1.max(u))
}

/// Spans of the layers: pieces of one layer, cut apart by a wall that runs into it, lie at the
/// same place across the wall and count as one.
fn layer_spans(meshes: &[Tri], a: V3, d: V3) -> Vec<Span> {
    let across = [-d[1], d[0], 0.0];
    let mut found: Vec<((f64, f64), [(f64, f64); 2])> = vec![];
    for m in meshes {
        let at = m.p.iter().fold(NONE, |r, p| wider(r, dot(sub(*p, a), across)));
        let side = sides(m, a, d, across);
        match found.iter_mut().find(|(o, _)| (o.0 - at.0).abs() < 1e-3 && (o.1 - at.1).abs() < 1e-3) {
            Some((_, s)) => {
                for (k, r) in s.iter_mut().zip(side) {
                    *k = (k.0.min(r.0), k.1.max(r.1));
                }
            }
            None => found.push((at, side)),
        }
    }
    found
        .into_iter()
        .map(|(_, [x, y])| Span { any: (x.0.min(y.0), x.1.max(y.1)), both: (x.0.max(y.0), x.1.min(y.1)) })
        .filter(|s| s.both.0.is_finite() && s.both.1.is_finite())
        .collect()
}

/// Stretch of the right and of the left side of a mesh along the axis.
fn sides(m: &Tri, a: V3, d: V3, across: V3) -> [(f64, f64); 2] {
    let mut side = [NONE, NONE];
    for t in &m.t {
        let [p, q, r] = t.map(|i| sub(m.p[i as usize], a));
        let n = cross(sub(q, p), sub(r, p));
        let (size, s) = (dot(n, n).sqrt(), dot(n, across));
        if size < 1e-12 || dot(n, d).abs() > 0.02 * size || s.abs() < 0.5 * size {
            continue;
        }
        let k = &mut side[(s > 0.0) as usize];
        for u in [dot(p, d), dot(q, d), dot(r, d)] {
            *k = wider(*k, u);
        }
    }
    side
}

/// Width of the body across the axis.
fn width(w: &PWall, meshes: &[Tri]) -> f64 {
    let (lo, hi) = meshes.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |r, m| {
        let (lo, hi) = offsets(&[(w.a, w.b, 0.0)], &m.p);
        (r.0.min(lo), r.1.max(hi))
    });
    hi - lo
}

/// Volume of a closed mesh; `None` when its surface does not close. A closed one has the same
/// volume measured along x, y and z.
fn closed_volume(m: &Tri) -> Option<f64> {
    let o = *m.p.first()?;
    let (mut v, mut area) = ([0.0; 3], 0.0);
    let mut open = [0.0; 3];
    for t in &m.t {
        let [p, q, r] = t.map(|i| sub(m.p[i as usize], o));
        let n = cross(sub(q, p), sub(r, p));
        for k in 0..3 {
            v[k] += n[k] * (p[k] + q[k] + r[k]) / 6.0;
        }
        area += dot(n, n).sqrt();
        open = add(open, n);
    }
    let same = (0..3).all(|k| (v[k] - v[0]).abs() <= 1e-4 * v[0].abs());
    (same && dot(open, open).sqrt() <= 1e-6 * area).then_some(v[0].abs())
}
