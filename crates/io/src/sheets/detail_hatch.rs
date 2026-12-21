// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Material symbols at detail scales (1:1 to 1:20, ISO 128-50, DIN 1356-1): soft insulation is a
//! zig-zag across its layer, timber shows its grain along a board and a cross on a cut end, a
//! layer thinner than a pen stroke (membrane, foil, sheet metal) is drawn solid and an air gap
//! stays empty. Other materials keep their usual hatch. Rings are paper mm.

use super::{Pen, CUT, HATCH};

/// The coarsest scale (1:n) drawn with detail symbols.
pub(super) const DETAIL_MAX: f64 = 20.0;
/// A layer thinner than this on paper, mm, reads as one heavy line.
const SOLID_BELOW: f64 = 0.9;

/// What a material is drawn as at detail scale; `None` keeps the ordinary hatch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Symbol {
    Empty,
    Solid,
    ZigZag,
    Grain,
    EndGrain,
}

type Pt = [f64; 2];

/// The axis of a layer: unit direction of its longest outline edge, the normal, the extents of
/// the outline along both (min, max).
pub(super) fn band(ring: &[Pt]) -> Option<(Pt, Pt, [f64; 2], [f64; 2])> {
    let n = ring.len();
    if n < 3 {
        return None;
    }
    let mut best = (0.0, [1.0, 0.0]);
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        if l > best.0 {
            best = (l, [(b[0] - a[0]) / l, (b[1] - a[1]) / l]);
        }
    }
    if best.0 < 1e-9 {
        return None;
    }
    let u = best.1;
    let v = [-u[1], u[0]];
    let (mut su, mut sv) = (
        [f64::INFINITY, f64::NEG_INFINITY],
        [f64::INFINITY, f64::NEG_INFINITY],
    );
    for p in ring {
        let (a, b) = (p[0] * u[0] + p[1] * u[1], p[0] * v[0] + p[1] * v[1]);
        su = [su[0].min(a), su[1].max(a)];
        sv = [sv[0].min(b), sv[1].max(b)];
    }
    Some((u, v, su, sv))
}

/// The symbol of `material` cut as `rings` (outer first) on paper.
pub(super) fn symbol(material: &str, rings: &[Vec<Pt>]) -> Option<Symbol> {
    let m = material.to_lowercase();
    if ["air", "cavity", "void"]
        .iter()
        .any(|w| m.split(|c: char| !c.is_alphanumeric()).any(|x| x == *w))
    {
        return Some(Symbol::Empty);
    }
    let (_, _, su, sv) = band(rings.first()?)?;
    let (len, t) = (su[1] - su[0], sv[1] - sv[0]);
    if t < SOLID_BELOW && len > 2.0 * t {
        return Some(Symbol::Solid);
    }
    let class = ddc_model::material_look::look_of(material).map(|l| l.key)?;
    let rigid = ["xps", "eps", "pir", "pur", "rigid", "board", "foam"]
        .iter()
        .any(|w| m.contains(w));
    match class {
        "insulation" if !rigid && len > 1.5 * t => Some(Symbol::ZigZag),
        "timber" if len >= 3.0 * t => Some(Symbol::Grain),
        "timber" => Some(Symbol::EndGrain),
        _ => None,
    }
}

/// Parts of segment `a`-`b` inside `rings` (even-odd: holes are out).
pub(super) fn clip(a: Pt, b: Pt, rings: &[Vec<Pt>]) -> Vec<[Pt; 2]> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let mut ts = vec![0.0, 1.0];
    for r in rings {
        for i in 0..r.len() {
            let (p, q) = (r[i], r[(i + 1) % r.len()]);
            let e = [q[0] - p[0], q[1] - p[1]];
            let den = d[0] * e[1] - d[1] * e[0];
            if den.abs() < 1e-12 {
                continue;
            }
            let w = [p[0] - a[0], p[1] - a[1]];
            let t = (w[0] * e[1] - w[1] * e[0]) / den;
            let s = (w[0] * d[1] - w[1] * d[0]) / den;
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&s) {
                ts.push(t);
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    let at = |t: f64| [a[0] + d[0] * t, a[1] + d[1] * t];
    let mut out = vec![];
    for w in ts.windows(2) {
        if w[1] - w[0] < 1e-9 {
            continue;
        }
        let mid = at((w[0] + w[1]) / 2.0);
        if rings.iter().filter(|r| inside(mid, r)).count() % 2 == 1 {
            out.push([at(w[0]), at(w[1])]);
        }
    }
    out
}

pub(super) fn inside(p: Pt, r: &[Pt]) -> bool {
    let mut c = false;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
        {
            c = !c;
        }
    }
    c
}

/// The strokes of `sym` over `rings`, paper mm.
pub(super) fn strokes(sym: Symbol, rings: &[Vec<Pt>]) -> Vec<[Pt; 2]> {
    let Some((u, v, su, sv)) = rings.first().and_then(|r| band(r)) else {
        return vec![];
    };
    let pt = |a: f64, b: f64| [u[0] * a + v[0] * b, u[1] * a + v[1] * b];
    let t = sv[1] - sv[0];
    let mut raw: Vec<[Pt; 2]> = vec![];
    match sym {
        Symbol::ZigZag => {
            // one stroke across the layer every half thickness, corners just inside the faces
            let (lo, hi) = (sv[0] + t * 0.06, sv[1] - t * 0.06);
            let pitch = (t * 0.5).clamp(1.0, 12.0);
            let mut a = su[0];
            let mut up = true;
            while a < su[1] {
                let (b0, b1) = if up { (lo, hi) } else { (hi, lo) };
                raw.push([pt(a, b0), pt(a + pitch, b1)]);
                a += pitch;
                up = !up;
            }
        }
        Symbol::Grain => {
            // lines along the board with a gentle wave, as growth rings seen from the side
            let step = (t / 4.0).clamp(0.6, 2.0);
            let (n, seg) = (((su[1] - su[0]) / 1.0).ceil().max(1.0) as usize, 1.0);
            let mut b = sv[0] + step / 2.0;
            let mut k = 0.0;
            while b < sv[1] {
                for i in 0..n {
                    let (a0, a1) = (su[0] + i as f64 * seg, su[0] + (i + 1) as f64 * seg);
                    let w = |a: f64| {
                        b + step * 0.18 * ((a - su[0]) / (6.0 + k) * std::f64::consts::TAU).sin()
                    };
                    raw.push([pt(a0, w(a0)), pt(a1, w(a1))]);
                }
                b += step;
                k += 1.3;
            }
        }
        Symbol::EndGrain => {
            raw.push([pt(su[0], sv[0]), pt(su[1], sv[1])]);
            raw.push([pt(su[0], sv[1]), pt(su[1], sv[0])]);
        }
        Symbol::Empty | Symbol::Solid => {}
    }
    raw.into_iter()
        .flat_map(|s| clip(s[0], s[1], rings))
        .collect()
}

/// Stones of concrete: rows and columns apart, and the size of the larger one, paper mm.
const STONE_STEP: f64 = 9.0;
const STONE: f64 = 1.5;

/// The stones of `rings`: small triangles, scattered but the same on every print, none cut by
/// an edge.
fn stones(rings: &[Vec<Pt>]) -> Vec<Vec<Pt>> {
    let Some(r) = rings.first() else { return vec![] };
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in r {
        for k in 0..2 {
            (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
        }
    }
    let (nx, ny) = (((hi[0] - lo[0]) / STONE_STEP).ceil() as usize, ((hi[1] - lo[1]) / STONE_STEP).ceil() as usize);
    let mut out = vec![];
    for i in 0..nx.min(200) {
        for j in 0..ny.min(200) {
            let h = (i * 7919 + j * 104_729 + i * j * 31) % 997;
            let part = |m: usize| (h % m) as f64 / m as f64;
            let c = [lo[0] + (i as f64 + 0.2 + 0.6 * part(13)) * STONE_STEP, lo[1] + (j as f64 + 0.2 + 0.6 * part(17)) * STONE_STEP];
            let (size, turn) = (STONE * (0.6 + 0.4 * part(5)), part(23) * std::f64::consts::TAU);
            let at = |k: usize, s: f64| {
                let a = turn + k as f64 * std::f64::consts::TAU / 3.0;
                [c[0] + s * a.cos(), c[1] + s * a.sin()]
            };
            // with air around it, so it touches no contour
            let clear = (0..3).all(|k| rings.iter().filter(|r| inside(at(k, 2.0 * size), r)).count() % 2 == 1);
            if clear {
                out.push((0..3).map(|k| at(k, size)).collect());
            }
        }
    }
    out
}

/// Stones over the hatch of carrying concrete in a detail: a screed has none.
pub(super) fn aggregate(pen: &mut Pen<'_>, rs: &[Vec<Pt>], material: &str, scale: f64, weight: f64) {
    if scale <= DETAIL_MAX && ddc_model::material_look::look_of(material).is_some_and(|l| l.key == "concrete") {
        for s in stones(rs) {
            pen.line(s, true, weight, HATCH);
        }
    }
}

/// Draws the detail symbol of `material`; false when the ordinary hatch is wanted.
pub(super) fn draw(
    pen: &mut Pen<'_>,
    rs: &[Vec<Pt>],
    material: &str,
    scale: f64,
    weight: f64,
) -> bool {
    if scale > DETAIL_MAX {
        return false;
    }
    let Some(sym) = symbol(material, rs) else {
        return false;
    };
    if sym == Symbol::Solid {
        pen.fill(rs.to_vec(), 0, CUT);
        return true;
    }
    for s in strokes(sym, rs) {
        pen.line(s.to_vec(), false, weight, HATCH);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Vec<Vec<Pt>> {
        vec![vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]]
    }

    #[test]
    fn each_material_class_gets_its_detail_symbol() {
        // a 160 mm wall layer at 1:10 is 16 mm wide on paper and long upright
        let wall = rect(16.0, 120.0);
        assert_eq!(symbol("Insulation", &wall), Some(Symbol::ZigZag));
        assert_eq!(symbol("Wool insulation", &wall), Some(Symbol::ZigZag));
        assert_eq!(
            symbol("XPS insulation", &wall),
            None,
            "rigid boards keep their cross hatch"
        );
        assert_eq!(symbol("Wood", &rect(120.0, 2.0)), Some(Symbol::Grain));
        assert_eq!(symbol("Timber", &rect(6.0, 8.0)), Some(Symbol::EndGrain));
        assert_eq!(symbol("Air gap", &wall), Some(Symbol::Empty));
        assert_eq!(
            symbol("Vapour barrier", &rect(120.0, 0.4)),
            Some(Symbol::Solid)
        );
        assert_eq!(symbol("Brick", &wall), None);
        assert_eq!(symbol("Concrete", &wall), None);
    }

    #[test]
    fn the_zig_zag_crosses_the_layer_and_stays_inside() {
        let wall = rect(16.0, 120.0);
        let s = strokes(Symbol::ZigZag, &wall);
        // about one stroke per half thickness along the layer
        assert!((13..=17).contains(&s.len()), "{}", s.len());
        for [a, b] in &s {
            for p in [a, b] {
                assert!(
                    p[0] >= -1e-9 && p[0] <= 16.0 + 1e-9 && p[1] >= -1e-9 && p[1] <= 120.0 + 1e-9,
                    "{p:?}"
                );
            }
            // every stroke spans most of the thickness
            assert!((a[0] - b[0]).abs() > 16.0 * 0.8, "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_sloped_layer_is_zig_zagged_along_its_slope() {
        // a roof layer at 30 degrees, 20 mm thick on paper
        let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
        let r = vec![vec![
            [0.0, 0.0],
            [100.0 * c, 100.0 * s],
            [100.0 * c - 20.0 * s, 100.0 * s + 20.0 * c],
            [-20.0 * s, 20.0 * c],
        ]];
        let st = strokes(Symbol::ZigZag, &r);
        assert!(st.len() >= 8, "{}", st.len());
        for [a, b] in &st {
            let across = ((b[0] - a[0]) * -s + (b[1] - a[1]) * c).abs();
            assert!(across > 20.0 * 0.8, "{across}");
        }
    }

    #[test]
    fn the_stones_of_concrete_lie_inside_and_stay_where_they_are() {
        let r = rect(60.0, 40.0);
        let s = stones(&r);
        assert!(s.len() >= 12, "{}", s.len());
        assert!(s.iter().flatten().all(|p| p[0] > 0.3 && p[0] < 59.7 && p[1] > 0.3 && p[1] < 39.7), "{s:?}");
        assert_eq!(s, stones(&r));
    }

    #[test]
    fn clipping_keeps_only_the_inside_and_leaves_holes_out() {
        let mut r = rect(10.0, 10.0);
        r.push(vec![[4.0, 4.0], [4.0, 6.0], [6.0, 6.0], [6.0, 4.0]]);
        let parts = clip([-5.0, 5.0], [15.0, 5.0], &r);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!((parts[0][0][0] - 0.0).abs() < 1e-9 && (parts[0][1][0] - 4.0).abs() < 1e-9);
        assert!((parts[1][0][0] - 6.0).abs() < 1e-9 && (parts[1][1][0] - 10.0).abs() < 1e-9);
    }
}
