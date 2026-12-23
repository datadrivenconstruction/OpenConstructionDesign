// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wind as a load on the frame. The pressures come from the request and nowhere else: this file
//! holds no wind map, no shape factor and no default. One net pressure acts on the whole facade,
//! bracing and columns carry it down by plain statics, braced bays press and lift at their feet,
//! light roofs lift by a pressure of their own. A first sizing, never a check.

use super::member_fit::P;
use super::struct_load::{Kind, Loads, TakeDown};
use super::struct_size as size;
use ddc_model::Model;

type Xy = (f64, f64);

/// The pressures a request may give end here, kN/m2: what is larger is a speed or another unit.
pub(super) const MOST: f64 = 10.0;
/// How far from the outline of a floor its outer columns may stand, m.
const RIM: f64 = 1.0;

impl Loads {
    /// The net wind pressure on the facade, kN/m2; 0 when none was given.
    pub(super) fn q(&self) -> f64 {
        self.wind.unwrap_or(0.0)
    }
}

/// What the reply says about the wind, and for what it was used.
pub(super) fn assumed(l: &Loads, used: &str) -> String {
    let q = l.q();
    if q <= 0.0 {
        return "wind: none was given, so no wind load is in the result; give wind, the net pressure on the facade by the code of the project, to size for it".to_string();
    }
    format!(
        "wind: {q:.2} kN/m2 as given, taken as push and suction together with its height and shape factors in it, the same on the whole facade; \
         it acts with all other loads at once, factor {:.2} on it for strength; used for {used}; preliminary, an engineer has to check",
        l.factor
    )
}

/// The box the supports of the building stand in, the highest member and the tallest column.
pub(super) struct Ext {
    pub x: (f64, f64),
    pub y: (f64, f64),
    pub z: (f64, f64),
    pub column: f64,
}

impl Ext {
    pub(super) fn of(td: &TakeDown) -> Option<Ext> {
        let none = (f64::INFINITY, f64::NEG_INFINITY);
        let mut e = Ext { x: none, y: none, z: none, column: 0.0 };
        for u in td.units.iter().filter(|u| matches!(u.kind, Kind::Column | Kind::Wall)) {
            for p in &u.pts {
                e.x = (e.x.0.min(p.0), e.x.1.max(p.0));
                e.y = (e.y.0.min(p.1), e.y.1.max(p.1));
                e.z.0 = e.z.0.min(p.2);
            }
            if u.kind == Kind::Column {
                e.column = e.column.max(u.len());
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
        q * self.across(along_x) * (self.z.1 - z).max(0.0)
    }

    /// Its moment about height `z`, kNm.
    pub(super) fn moment(&self, q: f64, along_x: bool, z: f64) -> f64 {
        self.shear(q, along_x, z) * (self.z.1 - z).max(0.0) / 2.0
    }
}

/// A column of the outer line bends between its floors under the wind on its share of facade, kNm.
pub(super) fn column_moment(q: f64, trib: f64, h: f64) -> f64 {
    q * trib * h * h / 8.0
}

/// Distance along a closed ring to its point nearest to `p`, and how far away that is.
fn on_ring(r: &[Xy], p: Xy) -> (f64, f64) {
    let (mut best, mut run) = ((0.0, f64::INFINITY), 0.0);
    for k in 0..r.len() {
        let (a, b) = (r[k], r[(k + 1) % r.len()]);
        let (d, v) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
        let l = d.0.hypot(d.1);
        let t = if l < 1e-9 { 0.0 } else { ((v.0 * d.0 + v.1 * d.1) / (l * l)).clamp(0.0, 1.0) };
        let off = (v.0 - d.0 * t).hypot(v.1 - d.1 * t);
        if off < best.1 - 1e-9 {
            best = (run + l * t, off);
        }
        run += l;
    }
    best
}

/// The width of facade each of the points near a ring takes: half the way along the ring to the
/// next one on both sides. Points in one place share theirs.
fn shares(ring: &[Xy], points: &[Xy]) -> Vec<Option<f64>> {
    let round: f64 = (0..ring.len()).map(|k| (ring[(k + 1) % ring.len()].0 - ring[k].0).hypot(ring[(k + 1) % ring.len()].1 - ring[k].1)).sum();
    let at: Vec<Option<f64>> = points.iter().map(|p| Some(on_ring(ring, *p)).filter(|x| x.1 <= RIM).map(|x| x.0)).collect();
    let mut stops: Vec<f64> = at.iter().flatten().copied().collect();
    stops.sort_by(f64::total_cmp);
    stops.dedup_by(|a, b| (*a - *b).abs() < 0.3);
    if stops.len() > 1 && round - stops[stops.len() - 1] + stops[0] < 0.3 {
        stops.pop();
    }
    let gap = |a: f64, b: f64| if b > a { b - a } else { b - a + round };
    let share = |s: f64| {
        let near = |x: f64| (x - s).abs().min(round - (x - s).abs());
        let k = (0..stops.len()).min_by(|a, b| near(stops[*a]).total_cmp(&near(stops[*b])))?;
        let n = stops.len();
        (n > 1).then(|| (gap(stops[(k + n - 1) % n], stops[k]) + gap(stops[k], stops[(k + 1) % n])) / 2.0)
    };
    at.into_iter().map(|s| s.and_then(&share)).collect()
}

/// Columns on the outline of a floor or roof they reach, each with the width of facade it takes (m).
pub(super) fn outer(td: &TakeDown) -> Vec<(usize, f64)> {
    let cols: Vec<usize> = (0..td.units.len()).filter(|i| td.units[*i].kind == Kind::Column).collect();
    let mut most: Vec<f64> = vec![0.0; cols.len()];
    for d in &td.decks {
        let Some(ring) = d.rings.first().filter(|r| r.len() >= 3) else { continue };
        // a floor above or below the column bounds no facade it stands in
        let reach: Vec<usize> = (0..cols.len())
            .filter(|k| {
                let z = td.units[cols[*k]].z();
                d.top > z.0 - 1.0 && d.top < z.1 + 1.0
            })
            .collect();
        let at: Vec<Xy> = reach.iter().map(|k| td.units[cols[*k]].pts[0]).map(|p| (p.0, p.1)).collect();
        for (k, w) in reach.iter().zip(shares(ring, &at)) {
            most[*k] = most[*k].max(w.unwrap_or(0.0));
        }
    }
    cols.into_iter().zip(most).filter(|x| x.1 > 0.0).collect()
}

/// One braced bay in a vertical plane: wind along x (or y), its ends in plan, from where to where
/// it reaches in the direction of the wind and in height (m).
#[derive(Clone, Copy, Debug)]
pub(super) struct Bay {
    pub along_x: bool,
    pub ends: (Xy, Xy),
    pub z: (f64, f64),
}

impl Bay {
    fn run(&self) -> (f64, f64) {
        if self.along_x {
            (self.ends.0 .0, self.ends.1 .0)
        } else {
            (self.ends.0 .1, self.ends.1 .1)
        }
    }

    fn off(&self) -> f64 {
        if self.along_x {
            (self.ends.0 .1 + self.ends.1 .1) / 2.0
        } else {
            (self.ends.0 .0 + self.ends.1 .0) / 2.0
        }
    }

    fn width(&self) -> f64 {
        self.run().1 - self.run().0
    }

    /// Whether it stiffens the storey that stands at height `z` (feet on a slope differ a little).
    fn at(&self, z: f64) -> bool {
        self.z.0 <= z + 1.5 && self.z.1 > z + 1.0
    }
}

/// The bays pieces of bracing make up: pieces in one plane whose ranges overlap are one bay.
pub(super) fn bays(pieces: &[(P, P)]) -> Vec<(Bay, Vec<usize>)> {
    let one = |a: P, b: P| {
        let (dx, dy) = ((b.0 - a.0).abs(), (b.1 - a.1).abs());
        let along_x = dx >= dy;
        let flip = if along_x { a.0 > b.0 } else { a.1 > b.1 };
        let (p, q) = if flip { (b, a) } else { (a, b) };
        (dx.hypot(dy) > 0.05).then_some(Bay { along_x, ends: ((p.0, p.1), (q.0, q.1)), z: (a.2.min(b.2), a.2.max(b.2)) })
    };
    let mut out: Vec<(Bay, Vec<usize>)> = vec![];
    for (i, (a, b)) in pieces.iter().enumerate() {
        let Some(p) = one(*a, *b) else { continue };
        let (lo, hi) = p.run();
        let same = |o: &Bay| o.along_x == p.along_x && (o.off() - p.off()).abs() < 1.0 && o.run().0 < hi - 0.2 && lo < o.run().1 - 0.2;
        match out.iter_mut().find(|(o, _)| same(o)) {
            Some((o, v)) => {
                if lo < o.run().0 {
                    o.ends.0 = p.ends.0;
                }
                if hi > o.run().1 {
                    o.ends.1 = p.ends.1;
                }
                o.z = (o.z.0.min(p.z.0), o.z.1.max(p.z.1));
                v.push(i);
            }
            None => out.push((p, vec![i])),
        }
    }
    out
}

/// How many of the bays that take wind along x (or y) stiffen the storey at height `z`.
fn working(bays: &[(Bay, Vec<usize>)], along_x: bool, z: f64) -> f64 {
    bays.iter().filter(|b| b.0.along_x == along_x && b.0.at(z)).count().max(1) as f64
}

/// The design axial force of the most loaded brace of a group, kN. Walls: the wind above a panel,
/// shared by the bays of its direction in that storey, one diagonal carrying all of it. Roof: the
/// end panel of a truss that takes the wind on the roof and the upper half of the columns under it.
pub(super) fn brace_force(e: &Ext, loads: &Loads, roof: bool, pieces: &[(P, P)]) -> f64 {
    let q = loads.q();
    if q <= 0.0 {
        return 0.0;
    }
    // force in the diagonal per unit of force along the wind
    let lever = |(a, b): (P, P), along_x: bool| {
        let (dx, dy, dz) = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
        let l = (dx * dx + dy * dy + dz * dz).sqrt();
        // a diagonal nearly across the wind takes none of it: the others of its truss do
        let reach = if along_x { dx.abs() } else { dy.abs() };
        l / reach.max(0.3 * l).max(1e-6)
    };
    let mut worst = 0.0f64;
    if roof {
        let eaves = pieces.iter().map(|p| p.0 .2.min(p.1 .2)).fold(f64::INFINITY, f64::min);
        let z = (eaves - e.column / 2.0).max(e.z.0);
        for p in pieces {
            for along_x in [true, false] {
                worst = worst.max(e.shear(q, along_x, z) / 2.0 * lever(*p, along_x));
            }
        }
    } else {
        let all = bays(pieces);
        for (bay, ids) in &all {
            for i in ids {
                let z = pieces[*i].0 .2.min(pieces[*i].1 .2);
                worst = worst.max(e.shear(q, bay.along_x, z) / working(&all, bay.along_x, z) * lever(pieces[*i], bay.along_x));
            }
        }
    }
    worst * loads.factor
}

/// The braced bays of wall bracing in the model (diagonals that rise more than half a metre).
pub(super) fn braced(m: &Model) -> Vec<(Bay, Vec<usize>)> {
    let rows: Vec<[f64; 6]> = super::rows::sql_rows(
        m,
        "SELECT b.ax, b.ay, b.az + l.elevation, b.bx, b.by, b.bz + l.elevation FROM brace b JOIN level l ON l.id = b.level",
        |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?]),
    );
    // the slope of a roof diagonal is far below that of a wall brace
    let steep = |r: &&[f64; 6]| (r[5] - r[2]).abs() > 0.5 && (r[5] - r[2]).abs() > 0.25 * (r[3] - r[0]).hypot(r[4] - r[1]);
    let pieces: Vec<(P, P)> = rows.iter().filter(steep).map(|r| ((r[0], r[1], r[2]), (r[3], r[4], r[5]))).collect();
    bays(&pieces)
}

/// What the wind presses a column that stands at `at`, its foot at height `z`, down by on one side
/// of a braced bay and lifts it by on the other, kN characteristic: the overturning moment above
/// the foot, shared by the bays of its direction, over the width of the bay.
pub(super) fn push_pull(e: &Ext, q: f64, all: &[(Bay, Vec<usize>)], at: Xy, z: f64) -> f64 {
    let near = |p: Xy| (p.0 - at.0).hypot(p.1 - at.1) < 0.6;
    all.iter()
        .map(|b| &b.0)
        .filter(|b| b.width() > 1.0 && b.z.1 > z + 1.0 && (near(b.ends.0) || near(b.ends.1)))
        .map(|b| {
            let foot = z.max(b.z.0);
            e.moment(q, b.along_x, foot) / working(all, b.along_x, foot) / b.width()
        })
        .fold(0.0, f64::max)
}

/// Side and depth of a square pad that presses the soil by no more than it bears and holds `up` kN
/// down with its own weight (25 kN/m3); None when no pad up to 4 m wide and 1.5 m deep does.
pub(super) fn pad_held(n: f64, up: f64, soil: f64, column: f64) -> Option<(f64, f64)> {
    let first = size::pad(n, soil, column);
    let steps = (((4.0 - first.0) / 0.1).round() as i64).max(0);
    (0..=steps).find_map(|k| {
        let side = ((first.0 + 0.1 * k as f64) * 1e6).round() / 1e6;
        let area = side * side;
        let deep = ((up / (25.0 * area) / 0.05 - 1e-9).ceil() * 0.05 * 1e6).round() / 1e6;
        let h = size::pad_depth(side, column, size::factored(n)).max(deep);
        (h <= 1.5 + 1e-9 && (h <= first.1 + 1e-9 || n / area + 25.0 * h <= soil + 1e-9))
            .then_some((side, h))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ext() -> Ext {
        Ext { x: (0.0, 12.0), y: (0.0, 6.0), z: (0.0, 7.0), column: 3.5 }
    }

    fn wind(q: f64) -> Loads {
        Loads { wind: Some(q), ..Loads::default() }
    }

    #[test]
    fn no_wind_is_made_up_when_none_is_given() {
        assert_eq!(Loads::default().q(), 0.0);
        assert!(assumed(&Loads::default(), "x").contains("no wind load is in the result"));
        assert!(assumed(&wind(0.8), "the braces").contains("0.80 kN/m2 as given"));
        assert_eq!(brace_force(&ext(), &Loads::default(), false, &[((0.0, 0.0, 0.0), (6.0, 0.0, 3.5))]), 0.0);
    }

    #[test]
    fn a_brace_takes_the_shear_of_its_storey_shared_by_the_bays_that_stand_there() {
        // wind along x meets 6 m x 7 m: 42 kN at 1 kN/m2; the lower storey has two bays, so 21 kN each
        let low = [((0.0, 0.0, 0.0), (6.0, 0.0, 3.5)), ((0.0, 6.0, 0.0), (6.0, 6.0, 3.5))];
        let along = 21.0 * (36.0f64 + 12.25).sqrt() / 6.0 * 1.4;
        assert!((brace_force(&ext(), &wind(1.0), false, &low) - along).abs() < 1e-9);
        // a third bay one storey up elsewhere takes nothing off the lower ones
        let more = [low[0], low[1], ((6.0, 0.0, 3.5), (12.0, 0.0, 7.0))];
        assert!((brace_force(&ext(), &wind(1.0), false, &more) - along).abs() < 1e-9);
        // one line of bracing takes all of it, and twice the wind doubles the force
        assert!((brace_force(&ext(), &wind(1.0), false, &low[..1]) - 2.0 * along).abs() < 1e-9);
        assert!((brace_force(&ext(), &wind(2.0), false, &low) - 2.0 * along).abs() < 1e-9);
    }

    #[test]
    fn a_roof_diagonal_carries_half_of_the_truss_whatever_the_number_of_panels() {
        // eaves at 3.5 m: wind on 7 - 1.75 m over 12 m along y is 63 kN, half of it at 45 degrees
        let one = [((0.0, 0.0, 3.5), (6.0, 6.0, 3.5))];
        let four = [one[0], ((6.0, 0.0, 3.5), (12.0, 6.0, 3.5)), ((0.0, 6.0, 3.5), (6.0, 0.0, 3.5)), ((6.0, 6.0, 3.5), (12.0, 0.0, 3.5))];
        let want = 63.0 / 2.0 * 2f64.sqrt() * 1.4;
        assert!((brace_force(&ext(), &wind(1.0), true, &one) - want).abs() < 1e-9);
        assert!((brace_force(&ext(), &wind(1.0), true, &four) - want).abs() < 1e-9);
    }

    #[test]
    fn diagonals_in_one_plane_that_overlap_make_one_bay() {
        let x = |x0: f64, x1: f64, y: f64| ((x0, y, 0.0), (x1, y, 3.5));
        let pieces = [x(0.0, 6.0, 0.0), x(6.0, 0.0, 0.0), x(0.0, 6.0, 3.0), x(12.0, 18.0, 0.0), ((0.0, 0.0, 0.0), (0.0, 6.0, 3.5))];
        let b = bays(&pieces);
        assert_eq!(b.len(), 4, "{b:?}");
        let first = b.iter().find(|b| b.0.along_x && b.0.off().abs() < 0.1).unwrap();
        assert_eq!(first.1, vec![0, 1]);
        assert_eq!(first.0.ends, ((0.0, 0.0), (6.0, 0.0)));
    }

    #[test]
    fn a_braced_bay_presses_and_lifts_the_columns_at_its_ends_only() {
        // two bays: 42 kN at 3.5 m is 147 kNm, half of it over 6 m
        let b = bays(&[((0.0, 0.0, 0.0), (6.0, 0.0, 3.5)), ((0.0, 6.0, 0.0), (6.0, 6.0, 3.5))]);
        assert!((push_pull(&ext(), 1.0, &b, (6.0, 0.0), 0.0) - 147.0 / 2.0 / 6.0).abs() < 1e-9);
        assert_eq!(push_pull(&ext(), 1.0, &b, (12.0, 0.0), 0.0), 0.0);
        assert_eq!(push_pull(&ext(), 1.0, &b, (6.0, 0.0), 3.5), 0.0, "the storey above the bay");
        // one bay alone takes the whole moment
        assert!((push_pull(&ext(), 1.0, &b[..1], (6.0, 0.0), 0.0) - 147.0 / 6.0).abs() < 1e-9);
    }

    #[test]
    fn a_column_takes_half_a_bay_of_facade_to_each_side() {
        let ring = [(0.0, 0.0), (18.0, 0.0), (18.0, 6.0), (0.0, 6.0)];
        let at = [(0.0, 0.0), (4.0, 0.0), (12.0, 0.2), (18.0, 0.0), (18.0, 6.0), (0.0, 6.0), (9.0, 3.0), (4.0, 0.0)];
        let w = shares(&ring, &at);
        assert_eq!(w[1].map(|v| (v * 1e6).round() / 1e6), Some(6.0), "4 m on one side, 8 m on the other");
        assert_eq!(w[7], w[1], "a column of the next storey in the same place");
        assert_eq!(w[6], None, "an inner column");
    }

    #[test]
    fn a_pad_holds_an_uplift_with_its_weight_and_does_not_overload_the_soil() {
        assert_eq!(pad_held(100.0, 0.0, 150.0, 0.3), Some(size::pad(100.0, 150.0, 0.3)));
        for (n, up, soil) in [(100.0, 60.0, 150.0), (300.0, 90.0, 100.0), (20.0, 200.0, 200.0)] {
            let (side, h) = pad_held(n, up, soil, 0.3).unwrap();
            assert!(25.0 * side * side * h >= up - 1e-6, "{side} {h}");
            assert!(n / (side * side) + 25.0 * h <= soil + 1e-6, "{side} {h}");
        }
        assert_eq!(pad_held(100.0, 900.0, 150.0, 0.3), None);
    }
}
