// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A slab's shape (vertex and point elevations, split lines, a drain) as one `elem_set` value.
//! The shape editor (`shape_edit`) and the assistant both write it with `set_slab_shape`, so the
//! model checks it the same way and it is one undo step.

use super::bad;
use ddc_geom::shape_edit::{ShapeLine, SlabShape, Thickness};
use ddc_geom::v2;
use ddc_model::{Error, Model};
use serde_json::{json, Map, Value as J};

pub const SHAPE: &str = "none, or {mode: varying (flat bottom) or constant (bottom follows), \
     vertices: [[ring 0 outer or 1.. hole, vertex index, dz m],..], points: [[x, y, dz m],..], \
     lines: [[ax, ay, bx, by, dz at a m, dz at b m],..]}; or {drain: [x, y, depth m]} as the drain tool makes it; \
     dz below 0 is down";

fn mode_text(t: Thickness) -> &'static str {
    match t {
        Thickness::Varying => "varying",
        Thickness::Constant => "constant",
    }
}

pub fn get(m: &Model, id: i64) -> Result<String, Error> {
    let Some(s) = m.slab_shape(id)? else {
        return Ok("none".into());
    };
    let vertices: Vec<J> = s
        .ring_dz
        .iter()
        .enumerate()
        .flat_map(|(r, ring)| ring.iter().enumerate().filter(|(_, z)| **z != 0.0).map(move |(k, z)| json!([r, k, z])))
        .collect();
    let points: Vec<J> = s.points.iter().map(|(p, z)| json!([p.x, p.y, z])).collect();
    let lines: Vec<J> = s.lines.iter().map(|l| json!([l.a.x, l.a.y, l.b.x, l.b.y, l.dza, l.dzb])).collect();
    Ok(json!({"mode": mode_text(s.mode), "vertices": vertices, "points": points, "lines": lines}).to_string())
}

fn nums(v: &J, n: usize, what: &str) -> Result<Vec<f64>, Error> {
    let row = v.as_array().filter(|a| a.len() == n);
    match row.map(|a| a.iter().map(J::as_f64).collect::<Option<Vec<f64>>>()) {
        Some(Some(x)) if x.iter().all(|f| f.is_finite()) => Ok(x),
        _ => bad(format!("each of {what} is {n} numbers: {v}")),
    }
}

fn rows<'a>(o: &'a Map<String, J>, key: &str) -> Result<&'a [J], Error> {
    match o.get(key) {
        None => Ok(&[][..]),
        Some(J::Array(a)) => Ok(a.as_slice()),
        Some(v) => bad(format!("{key} is a list: {v}")),
    }
}

/// The shape a value describes over the slab's rings.
fn read(m: &Model, id: i64, o: &Map<String, J>) -> Result<SlabShape, Error> {
    if let Some(k) = o.keys().find(|k| !["mode", "vertices", "points", "lines", "drain"].contains(&k.as_str())) {
        return bad(format!("a shape has mode, vertices, points, lines or drain, not {k}"));
    }
    let rings = m.slab_rings(id)?;
    let mode = match o.get("mode").map(|v| v.as_str()) {
        None => m.slab_shape(id)?.map_or(Thickness::Varying, |s| s.mode),
        Some(Some("varying")) => Thickness::Varying,
        Some(Some("constant")) => Thickness::Constant,
        Some(_) => return bad("mode is varying or constant"),
    };
    if let Some(d) = o.get("drain") {
        if o.keys().any(|k| k != "drain" && k != "mode") {
            return bad("a drain makes the whole shape: give it alone (mode may stay)");
        }
        let d = nums(d, 3, "drain")?;
        let outer: Vec<_> = rings.first().into_iter().flatten().map(|p| v2(p.0, p.1)).collect();
        let mut s = SlabShape::drain(&outer, v2(d[0], d[1]), d[2].abs());
        s.mode = mode;
        return Ok(s);
    }
    let mut s = SlabShape { mode, ..Default::default() };
    for v in rows(o, "vertices")? {
        let x = nums(v, 3, "vertices")?;
        let (r, k) = (x[0] as usize, x[1] as usize);
        let fits = x[0] >= 0.0 && x[1] >= 0.0 && x[0].fract() == 0.0 && x[1].fract() == 0.0;
        let Some(ring) = rings.get(r).filter(|ring| fits && k < ring.len()) else {
            return bad(format!("no vertex {} of ring {} (the slab has {} rings)", x[1], x[0], rings.len()));
        };
        if s.ring_dz.len() <= r {
            s.ring_dz.resize(r + 1, vec![]);
        }
        s.ring_dz[r].resize(ring.len(), 0.0);
        s.ring_dz[r][k] = x[2];
    }
    for v in rows(o, "points")? {
        let x = nums(v, 3, "points")?;
        s.points.push((v2(x[0], x[1]), x[2]));
    }
    for v in rows(o, "lines")? {
        let x = nums(v, 6, "lines")?;
        s.lines.push(ShapeLine { a: v2(x[0], x[1]), b: v2(x[2], x[3]), dza: x[4], dzb: x[5] });
    }
    Ok(s)
}

pub fn set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    if t.trim().eq_ignore_ascii_case("none") {
        return if m.slab_shape(id)?.is_some() { m.set_slab_shape(id, None) } else { Ok(()) };
    }
    let v: J = serde_json::from_str(t).map_err(|e| Error::Invalid(format!("a shape is none or an object: {e}")))?;
    let Some(o) = v.as_object() else {
        return bad("a shape is none or an object {mode, vertices, points, lines} or {drain}");
    };
    let s = read(m, id, o)?;
    m.set_slab_shape(id, Some(&s))
}
