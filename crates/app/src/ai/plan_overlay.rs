// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Our plan in one colour over the person's picture, in tiles large enough to read door swings:
//! what a model that sees looks at before it says a plan is done.

use super::place_underlay::Placed;
use super::session::{encode_png, Core};
use ddc_ai::ImageData;
use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol, V2};
use serde_json::{json, Value as J};
use std::sync::Arc;

/// Side of a tile in pixels; with `MOST_TILES` it keeps a look well inside a turn's tokens.
const TILE: u32 = 900;
const MOST_TILES: u32 = 6;
/// Pixels per metre a door swing still reads at, and the most that is worth sending.
const SCALE: (f64, f64) = (60.0, 150.0);
const OURS: [u8; 4] = [0, 90, 255, 255];
const DIFFERENCE: [u8; 4] = [220, 20, 60, 255];

/// What a model that takes no pictures is told instead.
pub const NOT_BY_EYE: &str = "the comparison was not made by eye (this model takes no pictures, or pictures are not allowed): say so to the person and do not claim the plan matches the picture";
/// What a model that sees is asked to do with the tiles.
pub const LOOK: &str = "look at every tile against the original picture (ours is blue, listed differences are red numbers): check each door's hinge and swing, windows, walls, furniture, stairs, terraces and railings; correct what does not match, compare again, and only then say it is done";

type Path = Vec<V2>;

fn rows<T>(c: &Core, sql: &str, p: i64, f: impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>, String> {
    let mut st = c.ed.model.sql().prepare(sql).map_err(|e| e.to_string())?;
    let out = st.query_map([p], |r| f(r)).map_err(|e| e.to_string())?.collect::<Result<_, _>>().map_err(|e| e.to_string());
    out
}

struct Hole {
    id: i64,
    door: bool,
    void: bool,
    from: f64,
    to: f64,
}

/// The level as plan strokes: wall faces broken at their openings, windows, door leaves with
/// their swings, furniture, floor outlines, stairs and railings.
fn strokes(c: &Core, level: i64) -> Result<Vec<Path>, String> {
    let m = &c.ed.model;
    let mut out: Vec<Path> = vec![];
    let walls: Vec<(i64, V2, V2, f64, f64)> = rows(
        c,
        "SELECT id, ax, ay, bx, by, bulge, COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=wall.wtype),0.1) FROM wall WHERE level=?1 ORDER BY id",
        level,
        |r| Ok((r.get(0)?, v2(r.get(1)?, r.get(2)?), v2(r.get(3)?, r.get(4)?), r.get(5)?, r.get(6)?)),
    )?;
    for (wall, a, b, bulge, t) in walls {
        let arc = (bulge != 0.0).then(|| ArcAxis::new(a, b, bulge, Tol::default()).ok()).flatten();
        let len = arc.as_ref().map_or((b - a).len(), ArcAxis::length);
        let straight = (b - a) * (1.0 / (b - a).len().max(1e-9));
        // the point of the axis at `s`, `off` to the left, and the direction there
        let frame = |s: f64| match &arc {
            Some(r) => (r.point_at(s), r.tangent_at(s)),
            None => (a + straight * s, straight),
        };
        let at = |s: f64, off: f64| {
            let (p, u) = frame(s);
            p + v2(-u.y, u.x) * off
        };
        let holes: Vec<Hole> = rows(c, "SELECT id, kind, along, width FROM opening WHERE wall=?1 ORDER BY along", wall, |r| {
            let kind: String = r.get(1)?;
            let from: f64 = r.get(2)?;
            Ok(Hole { id: r.get(0)?, door: kind == "door", void: kind == "void", from, to: from + r.get::<_, f64>(3)? })
        })?;
        let mut run = |from: f64, to: f64| {
            if to - from > 1e-3 {
                let n = ((to - from) / 0.1).ceil().max(1.0) as usize;
                for off in [t / 2.0, -t / 2.0] {
                    out.push((0..=n).map(|i| at(from + (to - from) * i as f64 / n as f64, off)).collect());
                }
            }
        };
        let mut s = 0.0;
        for h in &holes {
            run(s, h.from);
            s = s.max(h.to);
        }
        run(s, len);
        for h in &holes {
            for jamb in [h.from, h.to] {
                out.push(vec![at(jamb, t / 2.0), at(jamb, -t / 2.0)]);
            }
            if h.void {
                continue;
            }
            if !h.door {
                for off in [t / 6.0, -t / 6.0] {
                    out.push(vec![at(h.from, off), at(h.to, off)]);
                }
                continue;
            }
            let swing = m.opening_swing(h.id).map_err(|e| e.to_string())?;
            let (hinge_s, other_s) = if swing.hinge { (h.to, h.from) } else { (h.from, h.to) };
            let side = if swing.side { -1.0 } else { 1.0 };
            let u = frame((h.from + h.to) / 2.0).1;
            let n = v2(-u.y, u.x) * side;
            let (hinge, other) = (at(hinge_s, side * t / 2.0), at(other_s, side * t / 2.0));
            let width = h.to - h.from;
            let d = (other - hinge) * (1.0 / (other - hinge).len().max(1e-9));
            out.push(vec![hinge, hinge + n * width]);
            out.push(
                (0..=24)
                    .map(|k| {
                        let q = std::f64::consts::FRAC_PI_2 * f64::from(k) / 24.0;
                        hinge + n * (width * q.cos()) + d * (width * q.sin())
                    })
                    .collect(),
            );
        }
    }
    // furniture as a crossed box where it stands
    for p in super::plan_compare::furniture(c, level)? {
        let q = |x: f64, y: f64| v2(p.0 + x, p.1 + y);
        out.push(vec![q(-0.25, -0.25), q(0.25, -0.25), q(0.25, 0.25), q(-0.25, 0.25), q(-0.25, -0.25), q(0.25, 0.25)]);
    }
    let closed = |ring: &[(f64, f64)]| {
        let mut path: Path = ring.iter().map(|p| v2(p.0, p.1)).collect();
        path.extend(path.first().copied());
        path
    };
    for ring in super::plan_compare::floors(c, level)? {
        out.push(closed(&ring));
    }
    for (_, _, rings) in crate::elem::stairs::footprints(m, level) {
        out.extend(rings.iter().map(|r| closed(r)));
    }
    Ok(out)
}

/// Columns of the digits 0..9 in a 3 x 5 grid, top row first.
const DIGITS: [u16; 10] = [0x7B6F, 0x2C97, 0x73E7, 0x73CF, 0x5BC9, 0x79CF, 0x79EF, 0x7249, 0x7BEF, 0x7BCF];

struct Canvas {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

impl Canvas {
    fn dot(&mut self, x: i64, y: i64, ink: [u8; 4]) {
        if x >= 0 && y >= 0 && x < i64::from(self.w) && y < i64::from(self.h) {
            let i = (y as usize * self.w as usize + x as usize) * 4;
            self.px[i..i + 4].copy_from_slice(&ink);
        }
    }

    /// A stroke three pixels wide.
    fn line(&mut self, a: (f64, f64), b: (f64, f64)) {
        let (w, h) = (f64::from(self.w), f64::from(self.h));
        if a.0.max(b.0) < -2.0 || a.1.max(b.1) < -2.0 || a.0.min(b.0) > w + 2.0 || a.1.min(b.1) > h + 2.0 {
            return;
        }
        let n = (((b.0 - a.0).hypot(b.1 - a.1)) * 2.0).ceil().clamp(1.0, 20_000.0) as usize;
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let (x, y) = ((a.0 + (b.0 - a.0) * t).round() as i64, (a.1 + (b.1 - a.1) * t).round() as i64);
            for (dx, dy) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy))) {
                self.dot(x + dx, y + dy, OURS);
            }
        }
    }

    fn number(&mut self, (x, y): (i64, i64), n: usize, ink: [u8; 4]) {
        for (k, ch) in n.to_string().bytes().enumerate() {
            let bits = DIGITS[usize::from(ch - b'0')];
            for row in 0..5_i64 {
                for col in 0..3_i64 {
                    if bits >> (14 - (row * 3 + col)) & 1 == 1 {
                        for (a, b) in (0..3_i64).flat_map(|a| (0..3_i64).map(move |b| (a, b))) {
                            self.dot(x + k as i64 * 12 + col * 3 + a, y + row * 3 + b, ink);
                        }
                    }
                }
            }
        }
    }

    /// A ring round a difference with its number beside it.
    fn mark(&mut self, (x, y): (i64, i64), n: usize) {
        const R: i64 = 14;
        for dy in -R..=R {
            for dx in -R..=R {
                let d = dx * dx + dy * dy;
                if d <= R * R && d >= (R - 3) * (R - 3) {
                    self.dot(x + dx, y + dy, DIFFERENCE);
                }
            }
        }
        self.number((x + R + 2, y - R), n, DIFFERENCE);
    }
}

/// Pixels per metre and tiles across and down for a `w` x `h` metre region.
fn layout(w: f64, h: f64, m_per_px: f64) -> (f64, u32, u32) {
    let mut k = (1.0 / m_per_px).clamp(SCALE.0, SCALE.1);
    loop {
        let n = |m: f64| (m * k / f64::from(TILE)).ceil().max(1.0) as u32;
        let (nx, ny) = (n(w), n(h));
        if nx.saturating_mul(ny) <= MOST_TILES {
            return (k, nx, ny);
        }
        k *= 0.9;
    }
}

/// The tiles and where each lies, with the differences of `at` marked and numbered from 1.
pub fn tiles(c: &Core, placed: &Placed, m_per_px: f64, at: &[(f64, f64)]) -> Result<(Vec<ImageData>, Vec<J>), String> {
    let image = placed.underlay.images.first().ok_or("no picture is placed")?;
    let (pw, ph, pic) = crate::mat_tex::decode_image(&image.data).ok_or("the picture does not decode")?;
    let [c0, c1, c2, c3] = image.corners;
    let strokes = strokes(c, placed.level)?;
    let ends = [c0, c1, c2, c3].into_iter().chain(strokes.iter().flatten().map(|p| (p.x, p.y)));
    let (lo, hi) = ends.fold(((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)), |(lo, hi), p| {
        ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1)))
    });
    let (w, h) = (hi.0 - lo.0, hi.1 - lo.1);
    if !(w > 0.0 && h > 0.0 && w < 1e5 && h < 1e5) {
        return Err("nothing to draw".into());
    }
    let (k, nx, ny) = layout(w, h, m_per_px);
    let (total_w, total_h) = ((w * k).ceil() as u32, (h * k).ceil() as u32);
    // model point of the whole canvas's pixel -> where it lies on the picture, 0..1 from its lower left
    let u = (c1.0 - c0.0, c1.1 - c0.1);
    let v = (c3.0 - c0.0, c3.1 - c0.1);
    let (uu, vv) = ((u.0 * u.0 + u.1 * u.1).max(1e-12), (v.0 * v.0 + v.1 * v.1).max(1e-12));
    let (mut images, mut places) = (vec![], vec![]);
    for (tx, ty) in (0..ny).flat_map(|ty| (0..nx).map(move |tx| (tx, ty))) {
        let (x0, y0) = (tx * TILE, ty * TILE);
        let (tw, th) = (TILE.min(total_w.saturating_sub(x0)).max(1), TILE.min(total_h.saturating_sub(y0)).max(1));
        let mut canvas = Canvas { w: tw, h: th, px: vec![255; (tw * th * 4) as usize] };
        for y in 0..th {
            let my = hi.1 - (f64::from(y0 + y) + 0.5) / k;
            for x in 0..tw {
                let mx = lo.0 + (f64::from(x0 + x) + 0.5) / k;
                let d = (mx - c0.0, my - c0.1);
                let (a, b) = ((d.0 * u.0 + d.1 * u.1) / uu, (d.0 * v.0 + d.1 * v.1) / vv);
                if !(0.0..1.0).contains(&a) || !(0.0..1.0).contains(&b) {
                    continue;
                }
                let px = ((a * f64::from(pw)) as u32).min(pw - 1);
                let py = (((1.0 - b) * f64::from(ph)) as u32).min(ph - 1);
                let from = (py as usize * pw as usize + px as usize) * 4;
                let to = (y as usize * tw as usize + x as usize) * 4;
                // paler than it is, so our colour stands out
                let alpha = u32::from(pic[from + 3]);
                for ch in 0..3 {
                    let on_white = (u32::from(pic[from + ch]) * alpha + 255 * (255 - alpha)) / 255;
                    canvas.px[to + ch] = (on_white + (255 - on_white) * 35 / 100) as u8;
                }
            }
        }
        let on = |p: (f64, f64)| ((p.0 - lo.0) * k - f64::from(x0), (hi.1 - p.1) * k - f64::from(y0));
        for s in &strokes {
            for pair in s.windows(2) {
                canvas.line(on((pair[0].x, pair[0].y)), on((pair[1].x, pair[1].y)));
            }
        }
        for (i, p) in at.iter().enumerate() {
            if p.0.is_finite() {
                let q = on(*p);
                canvas.mark((q.0.round() as i64, q.1.round() as i64), i + 1);
            }
        }
        let n = images.len() + 1;
        canvas.number((6, 6), n, OURS);
        let r2 = |x: f64| (x * 100.0).round() / 100.0;
        let region = [lo.0 + f64::from(x0) / k, hi.1 - f64::from(y0 + th) / k, lo.0 + f64::from(x0 + tw) / k, hi.1 - f64::from(y0) / k];
        places.push(json!({"tile": n, "region_m": region.map(r2)}));
        images.push(ImageData { mime: "image/png", bytes: Arc::new(encode_png(&canvas.px, tw, th)?), width: tw, height: th });
    }
    Ok((images, places))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_keep_the_scale_until_there_are_too_many() {
        assert_eq!(layout(8.0, 4.0, 0.01), (100.0, 1, 1));
        // a coarse picture is enlarged, so a door swing still reads
        assert_eq!(layout(8.0, 4.0, 0.1).0, 60.0);
        let (k, nx, ny) = layout(80.0, 60.0, 0.02);
        assert!(nx * ny <= MOST_TILES && k < 60.0 && k > 20.0, "{k} {nx}x{ny}");
    }

    #[test]
    fn a_mark_and_its_number_stay_inside_the_tile() {
        let mut c = Canvas { w: 40, h: 40, px: vec![255; 40 * 40 * 4] };
        c.mark((39, 0), 12);
        c.line((-10.0, 20.0), (60.0, 20.0));
        assert!(c.px.chunks_exact(4).any(|p| p == DIFFERENCE));
        assert!(c.px.chunks_exact(4).any(|p| p == OURS));
    }
}
