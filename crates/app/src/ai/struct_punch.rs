// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Punching of a slab at the columns it lies on. Statics only: the force a column takes from a
//! slab over the area of a control surface around it, v = V / (u d). Where that surface lies and
//! what stress it resists depend on the design code, so the user gives both; nothing is assumed
//! and no table of any norm is used.

use std::collections::BTreeMap;

use ddc_model::{MemberShape, Model};

use super::struct_load::{inside, Kind, TakeDown, Unit};

/// What the user gave; a comparison needs all three.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Punch {
    /// Effective depth of the slab, m.
    pub depth: Option<f64>,
    /// Distance of the control perimeter from the column face, in effective depths.
    pub at: Option<f64>,
    /// Punching shear stress the slab resists without reinforcement, MPa.
    pub stress: Option<f64>,
}

const SHOWN: usize = 6;

/// Length of the perimeter `a` from the face of a column, turned by `turned` rad, that lies in one
/// of the slabs `rings`.
fn perimeter(
    at: (f64, f64),
    (b, h, round, turned): (f64, f64, bool, f64),
    a: f64,
    slabs: &[&Vec<Vec<(f64, f64)>>],
) -> f64 {
    use std::f64::consts::{FRAC_PI_2, PI};
    const N: usize = 1440;
    let (x, y) = (b / 2.0, h / 2.0);
    // the whole line: a circle, or the sides moved out by `a` with rounded corners
    let full = if round {
        PI * (b + 2.0 * a)
    } else {
        2.0 * (b + h) + 2.0 * PI * a
    };
    let point = |s: f64| {
        if round {
            let t = s / full * 2.0 * PI;
            return ((x + a) * t.cos(), (x + a) * t.sin());
        }
        let arc = FRAC_PI_2 * a;
        let mut s = s;
        for (side, (cx, cy), turn) in [
            (h, (x, -y), 0.0),
            (b, (x, y), 1.0),
            (h, (-x, y), 2.0),
            (b, (-x, -y), 3.0),
        ] {
            // one side, then the corner after it
            let (nx, ny) = ((turn * FRAC_PI_2).cos(), (turn * FRAC_PI_2).sin());
            if s < side {
                return (cx + a * nx - ny * s, cy + a * ny + nx * s);
            }
            s -= side;
            if s < arc {
                let t = turn * FRAC_PI_2 + s / a.max(1e-9);
                let (kx, ky) = (cx - ny * side, cy + nx * side);
                return (kx + a * t.cos(), ky + a * t.sin());
            }
            s -= arc;
        }
        (x + a, -y)
    };
    let within = (0..N)
        .filter(|i| {
            let p = point((*i as f64 + 0.5) / N as f64 * full);
            let (s, c) = turned.sin_cos();
            let p = (at.0 + p.0 * c - p.1 * s, at.1 + p.0 * s + p.1 * c);
            slabs.iter().any(|r| inside(r, p))
        })
        .count();
    full * within as f64 / N as f64
}

/// Lines for the reply: the columns under a slab with no beam there, the most stressed first.
pub(super) fn said(m: &Model, td: &TakeDown, factor: f64, punch: Punch) -> Vec<String> {
    // by column and height of the slab: the force, and the slabs around
    let mut at: BTreeMap<(usize, i64), (f64, Vec<usize>)> = BTreeMap::new();
    for (k, d) in td.decks.iter().enumerate().filter(|d| d.1.slab.is_some()) {
        for (&u, &kn) in d.by.iter().zip(&d.shares) {
            if td.units[u].kind == Kind::Column {
                let e = at.entry((u, (d.top * 100.0).round() as i64)).or_default();
                e.0 += kn * factor;
                e.1.push(k);
            }
        }
    }
    if at.is_empty() {
        return vec![];
    }
    let (Some(depth), Some(far)) = (punch.depth, punch.at) else {
        return vec![format!(
            "punching at {} columns: NOT checked. Give slab_depth (effective depth, m), punching_at (control perimeter from the face, in effective depths) and punching_stress (resisted, MPa), all from the design code used",
            at.len()
        )];
    };
    let types = m.member_types().unwrap_or_default();
    let section = |u: &Unit| {
        let round = types
            .iter()
            .any(|t| t.0 == u.mtype && matches!(t.2, MemberShape::Circle { .. }));
        let id = u.ids.first().copied().unwrap_or(0);
        (u.b, u.h, round, m.column(id).map_or(0.0, |c| c.rotation))
    };
    let mut rows: Vec<(f64, String)> = at
        .iter()
        .map(|(&(u, _), (kn, decks))| {
            let c = &td.units[u];
            let slabs: Vec<_> = decks.iter().map(|k| &td.decks[*k].rings).collect();
            let length = perimeter((c.pts[0].0, c.pts[0].1), section(c), far * depth, &slabs);
            let name = &td.decks[decks[0]].name;
            let id = c.ids.first().copied().unwrap_or(0);
            if length < 1e-6 {
                return (f64::INFINITY, format!("punching, column:{id} under {name}: NOT checked, the control perimeter lies outside the slab"));
            }
            let mpa = kn / (length * depth) / 1000.0;
            let verdict = match punch.stress {
                Some(r) if mpa <= r => format!("your resistance {r:.2} MPa: within"),
                Some(r) => format!("your resistance {r:.2} MPa: OVER"),
                None => "no punching_stress given: NOT compared".to_string(),
            };
            (mpa, format!("punching, column:{id} under {name}: V = {kn:.0} kN (design), u = {length:.2} m, d = {depth:.3} m, v = V / (u d) = {mpa:.2} MPa; {verdict}"))
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    let over = punch
        .stress
        .map(|r| rows.iter().filter(|x| x.0 > r).count());
    let mut out: Vec<String> = rows.into_iter().map(|x| x.1).collect();
    let more = out.len().saturating_sub(SHOWN);
    out.truncate(SHOWN);
    out.push(format!(
        "punching by statics only (force over control surface; your perimeter and resistance), at {} columns{}{}. NOT included: the moment the column takes from the slab (matters at edge and corner columns), punching reinforcement, the load inside the perimeter is not taken off",
        out.len() + more,
        over.map_or(String::new(), |n| format!(", {n} over")),
        if more > 0 { format!(", the {SHOWN} most stressed shown") } else { String::new() }
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square column 0.4 m, perimeter 0.3 m from its face: 1.6 + 0.6 pi in the middle of a slab,
    /// half of it at an edge, a quarter at a corner; a round one is a circle.
    #[test]
    fn the_control_perimeter_is_cut_by_the_edges_of_the_slab() {
        let slab = vec![vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)]];
        let u = |at, round| perimeter(at, (0.4, 0.4, round, 0.0), 0.3, &[&slab]);
        let whole = 1.6 + 0.6 * std::f64::consts::PI;
        assert!((u((3.0, 3.0), false) - whole).abs() < 0.005);
        assert!((u((0.0, 3.0), false) - whole / 2.0).abs() < 0.01);
        assert!((u((0.0, 0.0), false) - whole / 4.0).abs() < 0.01);
        assert!((u((3.0, 3.0), true) - std::f64::consts::PI).abs() < 0.005);
    }

    /// A column 0.6 by 0.2 m, 0.35 m from an edge, perimeter 0.3 m out: what the edge cuts off
    /// depends on the way the column is turned.
    #[test]
    fn a_turned_column_turns_its_perimeter() {
        let slab = vec![vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)]];
        let u = |deg: f64| {
            let column = (0.6, 0.2, false, deg.to_radians());
            perimeter((0.35, 3.0), column, 0.3, &[&slab])
        };
        for (deg, want) in [(0.0, 2.443), (30.0, 2.519), (90.0, 2.534)] {
            assert!((u(deg) - want).abs() < 0.01, "{deg}: {} for {want}", u(deg));
        }
    }
}
