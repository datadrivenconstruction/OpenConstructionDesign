// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Compares every native wall with its body in the file: a wall that came in with clearly more or
//! less volume has lost a part of its shape, and the report names it.

use super::tess::{sub, Tri};
use super::*;

/// Share of the volume that may differ: rounding, facets of arcs, small joints of layers.
const SHARE: f64 = 0.01;

/// Adds one warning per simplified wall. Runs after the openings: a body may have them cut or not.
pub(super) fn note(rd: &mut Rd, pl: &mut Plan, walls: &HashMap<u32, (Vec<usize>, Frame, f64)>) {
    let mut holes: HashMap<usize, Vec<&POpening>> = HashMap::new();
    for o in &pl.openings {
        holes.entry(o.wall).or_default().push(o);
    }
    let mut ids: Vec<u32> = walls.keys().copied().collect();
    ids.sort_unstable();
    let f = rd.f;
    let mut lines = vec![];
    for id in ids {
        let Some(e) = f.get(id) else { continue };
        let parts: Vec<(&PWall, &[&POpening])> = walls[&id]
            .0
            .iter()
            .map(|w| (&pl.walls[*w], holes.get(w).map_or(&[][..], |v| v.as_slice())))
            .collect();
        if let Ok(Some(what)) = differs(rd, e, &parts) {
            let name = Rd::arg(e, 2).as_str().unwrap_or_default();
            lines.push(format!("#{id} {name}: the shape of the wall is simplified: {what}; check it"));
        }
    }
    pl.report.warnings.extend(lines);
}

fn differs(rd: &mut Rd, e: &Entity, parts: &[(&PWall, &[&POpening])]) -> Result<Option<String>, Why> {
    let segs: Vec<_> = parts.iter().map(|(w, _)| (w.a, w.b, w.bulge)).collect();
    // the thickness of the body, not of the layers: only the shape is compared
    let (lo, hi) = offsets(&segs, &rd.body_world(e)?);
    let thick = hi - lo;
    if !(thick > 1e-6 && thick.is_finite()) {
        return Ok(None);
    }
    // joints change the ends of a wall: one straight wall is compared between them
    let ends = match parts {
        [(w, _)] if w.bulge == 0.0 => Some((*w, (2.0 * thick).min(axis_len(w) / 4.0))),
        _ => None,
    };
    let joint = ends.map_or(0.0, |e| e.1);
    let (mut whole, mut cut, mut slack) = (0.0, 0.0, 0.0);
    for (w, holes) in parts {
        let (u0, u1) = (joint, axis_len(w) - joint);
        let face = match &w.top {
            Some(t) => ddc_geom::top::area_under(t, u0, u1, 0.0, 1e6),
            None => mid_length(w, u1 - u0, (lo + hi) / 2.0) * w.height,
        };
        whole += face * thick;
        cut += holes
            .iter()
            .map(|o| ((o.along + o.width).min(u1) - o.along.max(u0)).max(0.0) * o.height * thick)
            .sum::<f64>();
        if ends.is_none() {
            slack += thick * thick * w.height;
        }
    }
    let fr = rd.product_frame(e)?;
    let (mut body, mut notes) = (0.0, vec![]);
    for item in rd.body_items(e)? {
        let mut m = match rd.item_mesh(item, 0, &mut notes) {
            Ok(m) => m,
            Err(w) if tess::is_curve_only(w) => continue,
            Err(w) => return Err(w),
        };
        m.transform(&fr);
        let Some(v) = closed_volume(&m) else { return Ok(None) };
        let Some((w, by)) = ends else {
            body += v;
            continue;
        };
        let l = axis_len(w);
        let d = [(w.b.0 - w.a.0) / l, (w.b.1 - w.a.1) / l, 0.0];
        m.clip(add([w.a.0, w.a.1, 0.0], mul(d, by)), mul(d, -1.0));
        m.clip(add([w.b.0, w.b.1, 0.0], mul(d, -by)), d);
        body += if m.is_empty() { 0.0 } else { closed_volume(&m).ok_or("open body")? };
    }
    if notes.contains(&"boolean difference not cut") {
        return Ok(Some("a cut of its body could not be read".into()));
    }
    // a side view cut out of the body: read as the top of the wall, not meshed
    if !notes.is_empty() || body.is_nan() || body <= 1e-9 {
        return Ok(None);
    }
    let near = if (body - whole).abs() < (body - whole + cut).abs() { whole } else { whole - cut };
    if (near - body).abs() <= SHARE * whole + slack {
        return Ok(None);
    }
    let by = (near / body - 1.0) * 100.0;
    let more = if by > 0.0 { "more" } else { "less" };
    Ok(Some(format!("it has about {:.0} % {more} volume than in the file", by.abs().max(1.0))))
}

/// Length of the middle of the body, which an arc axis on a face does not have.
fn mid_length(w: &PWall, len: f64, mid: f64) -> f64 {
    if w.bulge == 0.0 {
        return len;
    }
    let turn = 4.0 * w.bulge.atan();
    len - turn * mid
}

/// Volume of a closed mesh; `None` when its surface does not close.
fn closed_volume(m: &Tri) -> Option<f64> {
    let o = *m.p.first()?;
    let (mut v, mut open, mut area) = (0.0, [0.0; 3], 0.0);
    for t in &m.t {
        let [p, q, r] = t.map(|i| sub(m.p[i as usize], o));
        let n = cross(sub(q, p), sub(r, p));
        v += dot(p, cross(q, r)) / 6.0;
        area += dot(n, n).sqrt();
        open = add(open, n);
    }
    (dot(open, open).sqrt() <= 1e-6 * area).then_some(v.abs())
}
