// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wind as a load on the frame, with no code behind it: one pressure on the whole building, shared
//! out by plain rules that every reply names. The walls of the building take it up as a push on
//! the windward face and a suction on the leeward one, bracing and columns carry it down, light
//! roofs lift, and braced bays overturn. It is an order of magnitude for sizing, never a check.

use super::member_fit::P;
use super::struct_load::{Kind, Loads, TakeDown};
use ddc_model::Model;

/// The pressure assumed when none is given, kN/m2 (a speed of about 31 m/s).
pub(super) const DEFAULT: f64 = 0.6;
/// Windward push and leeward suction together, as a share of the pressure.
pub(super) const WALLS: f64 = 1.3;
/// The push on one face alone: what a column of the outer line bends under.
pub(super) const FACE: f64 = 0.8;
/// The lift on a light roof.
pub(super) const ROOF_UP: f64 = 0.7;
/// Permanent load of a light roofing without the snow or maintenance load, kN/m2.
pub(super) const ROOF_DEAD: f64 = 0.3;
/// Kinetic pressure of air per square of the speed, kN/m2 per (m/s)2.
const AIR: f64 = 0.000_612_5;

/// A pressure in kN/m2 from what was given: up to 5 as it is, above 5 a speed in m/s.
pub(super) fn pressure(v: f64) -> f64 {
    if v > 5.0 {
        AIR * v * v
    } else {
        v
    }
}

impl Loads {
    /// The wind pressure of the request or the default, kN/m2.
    pub(super) fn q(&self) -> f64 {
        self.wind.unwrap_or(DEFAULT)
    }
}

/// What the reply says about the wind, and for what it was used.
pub(super) fn assumed(l: &Loads, used: &str) -> String {
    let q = l.q();
    if q <= 0.0 {
        return "wind: none was given (0), no wind load is in the result".to_string();
    }
    let speed = (q / AIR).sqrt();
    let source = if l.wind.is_some() { "given" } else { "assumed, none was given" };
    format!(
        "wind: {q:.2} kN/m2 ({speed:.0} m/s) {source}, the same on the whole building: windward push {FACE} and leeward suction {:.1} of it together {WALLS}, \
         light roofs lift {ROOF_UP}, factor {:.2} on it for strength; no terrain, height or shape factors and no country standard; used for {used}",
        WALLS - FACE,
        l.factor
    )
}

/// The box the supports of the building stand in, and the highest member.
pub(super) struct Ext {
    pub x: (f64, f64),
    pub y: (f64, f64),
    pub z: (f64, f64),
}

impl Ext {
    pub(super) fn of(td: &TakeDown) -> Option<Ext> {
        let mut e = Ext { x: (f64::INFINITY, f64::NEG_INFINITY), y: (f64::INFINITY, f64::NEG_INFINITY), z: (f64::INFINITY, f64::NEG_INFINITY) };
        for u in td.units.iter().filter(|u| matches!(u.kind, Kind::Column | Kind::Wall)) {
            for p in &u.pts {
                e.x = (e.x.0.min(p.0), e.x.1.max(p.0));
                e.y = (e.y.0.min(p.1), e.y.1.max(p.1));
                e.z.0 = e.z.0.min(p.2);
            }
        }
        for u in &td.units {
            e.z.1 = e.z.1.max(u.z().1);
        }
        (e.x.0 <= e.x.1 && e.z.0 < e.z.1).then_some(e)
    }

    /// The width of the face wind blowing along x (or y) meets.
    fn across(&self, along_x: bool) -> f64 {
        let w = if along_x { self.y.1 - self.y.0 } else { self.x.1 - self.x.0 };
        w.max(1.0)
    }

    /// The horizontal force of the wind on the building above height `z`, kN, characteristic.
    pub(super) fn shear(&self, q: f64, along_x: bool, z: f64) -> f64 {
        WALLS * q * self.across(along_x) * (self.z.1 - z).max(0.0)
    }

    /// Its moment about the foot of the building, kNm.
    pub(super) fn moment(&self, q: f64, along_x: bool) -> f64 {
        let h = self.z.1 - self.z.0;
        WALLS * q * self.across(along_x) * h * h / 2.0
    }
}

/// A column of the outer line bends between its floors under the push on its share of facade, kNm.
pub(super) fn column_moment(q: f64, trib: f64, h: f64) -> f64 {
    FACE * q * trib * h * h / 8.0
}

fn plan_gap(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (d, v) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
    let l2 = d.0 * d.0 + d.1 * d.1;
    let t = if l2 < 1e-12 { 0.0 } else { ((v.0 * d.0 + v.1 * d.1) / l2).clamp(0.0, 1.0) };
    (p.0 - a.0 - d.0 * t).hypot(p.1 - a.1 - d.1 * t)
}

/// Columns on the outline of a floor or roof, each with the width of facade it takes (m): the
/// mean distance to its two nearest neighbours on the outline.
pub(super) fn outer(td: &TakeDown) -> Vec<(usize, f64)> {
    let rings: Vec<&Vec<(f64, f64)>> = td.decks.iter().filter_map(|d| d.rings.first()).collect();
    let on = |p: (f64, f64)| {
        rings.iter().any(|r| (0..r.len()).any(|k| plan_gap(p, r[k], r[(k + 1) % r.len()]) <= 0.5))
    };
    let at = |i: usize| (td.units[i].pts[0].0, td.units[i].pts[0].1);
    let cols: Vec<usize> = (0..td.units.len()).filter(|i| td.units[*i].kind == Kind::Column && on(at(*i))).collect();
    cols.iter()
        .map(|i| {
            let p = at(*i);
            let mut d: Vec<f64> = cols.iter().map(|j| (at(*j).0 - p.0).hypot(at(*j).1 - p.1)).filter(|d| *d > 0.3).collect();
            d.sort_by(f64::total_cmp);
            d.dedup_by(|a, b| (*a - *b).abs() < 0.05);
            let w = match d.as_slice() {
                [] => 0.0,
                [a] => *a,
                [a, b, ..] => (a + b) / 2.0,
            };
            (*i, w.min(12.0))
        })
        .collect()
}

/// One braced bay in a vertical plane: wind along x (or y), where the plane lies across, from
/// where to where along it (m).
#[derive(Clone, Copy, Debug)]
pub(super) struct Bay {
    pub along_x: bool,
    pub off: f64,
    pub lo: f64,
    pub hi: f64,
}

/// The bays pieces of bracing make up: pieces in one plane whose ranges overlap are one bay.
pub(super) fn bays(pieces: &[(P, P)]) -> Vec<(Bay, Vec<usize>)> {
    let one = |a: P, b: P| {
        let (dx, dy) = ((b.0 - a.0).abs(), (b.1 - a.1).abs());
        let along_x = dx >= dy;
        let (c0, c1, off) = if along_x { (a.0, b.0, (a.1 + b.1) / 2.0) } else { (a.1, b.1, (a.0 + b.0) / 2.0) };
        (dx.hypot(dy) > 0.05).then_some(Bay { along_x, off, lo: c0.min(c1), hi: c0.max(c1) })
    };
    let mut out: Vec<(Bay, Vec<usize>)> = vec![];
    for (i, (a, b)) in pieces.iter().enumerate() {
        let Some(p) = one(*a, *b) else { continue };
        let same = |o: &Bay| o.along_x == p.along_x && (o.off - p.off).abs() < 1.0 && o.lo < p.hi - 0.2 && p.lo < o.hi - 0.2;
        match out.iter_mut().find(|(o, _)| same(o)) {
            Some((o, v)) => {
                o.lo = o.lo.min(p.lo);
                o.hi = o.hi.max(p.hi);
                v.push(i);
            }
            None => out.push((p, vec![i])),
        }
    }
    out
}

/// The braced bays of wall bracing in the model (diagonals that rise more than a metre).
pub(super) fn braced(m: &Model) -> Vec<Bay> {
    let rows: Vec<[f64; 6]> = super::rows::sql_rows(
        m,
        "SELECT b.ax, b.ay, b.az + l.elevation, b.bx, b.by, b.bz + l.elevation FROM brace b JOIN level l ON l.id = b.level",
        |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?]),
    );
    let pieces: Vec<(P, P)> = rows.iter().filter(|r| (r[5] - r[2]).abs() > 1.0).map(|r| ((r[0], r[1], r[2]), (r[3], r[4], r[5]))).collect();
    bays(&pieces).into_iter().map(|b| b.0).collect()
}

/// Wind uplift at the foot of the columns at both ends of the braced bays, kN characteristic: the
/// overturning moment of the whole building shared by the bays of its direction, over the width
/// of the bay.
pub(super) fn overturn(e: &Ext, q: f64, bays: &[Bay]) -> Vec<((f64, f64), f64)> {
    let mut out = vec![];
    for along_x in [true, false] {
        let mine: Vec<&Bay> = bays.iter().filter(|b| b.along_x == along_x && b.hi - b.lo > 1.0).collect();
        if mine.is_empty() {
            continue;
        }
        let share = e.moment(q, along_x) / mine.len().max(2) as f64;
        for b in mine {
            let up = share / (b.hi - b.lo);
            for c in [b.lo, b.hi] {
                out.push((if along_x { (c, b.off) } else { (b.off, c) }, up));
            }
        }
    }
    out
}

/// The area of the light roofs and roof slabs of the take-down, m2.
pub(super) fn roof_area(td: &TakeDown) -> f64 {
    let area = |r: &[(f64, f64)]| super::struct_load::ring_area(r);
    td.decks
        .iter()
        .filter(|d| !d.rings.is_empty() && (d.name.starts_with("roof") || d.name.starts_with("light roof")))
        .map(|d| area(&d.rings[0]) - d.rings[1..].iter().map(|r| area(r)).sum::<f64>())
        .sum()
}

/// The depth a pad of side `side` must have so that its own weight (25 kN/m3) holds down `up` kN.
pub(super) fn hold_down(up: f64, side: f64, depth: f64) -> f64 {
    let need = up / (25.0 * side * side).max(1e-6);
    (((need / 0.05 - 1e-9).ceil() * 0.05 * 1e6).round() / 1e6).max(depth)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speed_above_five_is_a_speed_and_below_it_a_pressure() {
        assert_eq!(pressure(0.8), 0.8);
        assert!((pressure(40.0) - 0.98).abs() < 1e-9);
        assert!((pressure((DEFAULT / AIR).sqrt()) - DEFAULT).abs() < 1e-9);
    }

    #[test]
    fn diagonals_in_one_plane_that_overlap_make_one_bay() {
        let x = |x0: f64, x1: f64, y: f64| ((x0, y, 0.0), (x1, y, 3.5));
        let pieces = [x(0.0, 6.0, 0.0), x(6.0, 0.0, 0.0), x(0.0, 6.0, 3.0), x(12.0, 18.0, 0.0), ((0.0, 0.0, 0.0), (0.0, 6.0, 3.5))];
        let b = bays(&pieces);
        assert_eq!(b.len(), 4, "{b:?}");
        let first = b.iter().find(|b| b.0.along_x && b.0.off.abs() < 0.1).unwrap();
        assert_eq!(first.1, vec![0, 1]);
        assert_eq!((first.0.lo, first.0.hi), (0.0, 6.0));
    }

    #[test]
    fn an_uplift_is_held_down_by_the_weight_of_the_pad() {
        // 90 kN on a pad of 2 m side: 0.9 m of concrete at 25 kN/m3, in steps of 50 mm
        assert!((hold_down(90.0, 2.0, 0.4) - 0.9).abs() < 1e-9);
        assert!((hold_down(1.0, 2.0, 0.4) - 0.4).abs() < 1e-9);
    }
}
