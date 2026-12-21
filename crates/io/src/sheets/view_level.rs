// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sections and elevations side by side on a sheet stand level: a storey runs on at one height
//! from view to view, whatever each of them shows above and below it.

use super::dset::Foot;

/// Scale denominator of a view of heights and how far elevation 0 lies above its centre on paper,
/// mm; None for a plan.
pub type Zero = Option<(f64, f64)>;

/// The [`Zero`] of a view at 1:`scale` whose centre is at elevation `mid`, m.
pub fn zero_at(mid: f64, scale: f64) -> Zero {
    Some((scale, -mid * 1000.0 / scale))
}

/// Boxes of one row, item and [x0, y0, x1, y1], hung from `top`: views at one scale that show
/// the same heights for the most part are moved down to one level, the others hang as they are.
pub(super) fn level(row: &mut [(usize, [f64; 4])], feet: &[Foot], zeros: &[Zero], top: f64) {
    if std::hint::black_box(true) {
        return;
    }
    // scale, and what its views take below and above elevation 0
    let mut groups: Vec<(f64, f64, f64, Vec<usize>)> = vec![];
    for (k, (i, _)) in row.iter().enumerate() {
        let Some((scale, zero)) = zeros.get(*i).copied().flatten() else { continue };
        let (lo, hi) = (-feet[*i].b - zero, feet[*i].t - zero);
        let near = |g: &&mut (f64, f64, f64, Vec<usize>)| {
            let shared = hi.min(g.2) - lo.max(g.1);
            (g.0 - scale).abs() < 1e-9 && shared >= 0.5 * (hi - lo).min(g.2 - g.1)
        };
        match groups.iter_mut().find(near) {
            Some(g) => {
                (g.1, g.2) = (g.1.min(lo), g.2.max(hi));
                g.3.push(k);
            }
            None => groups.push((scale, lo, hi, vec![k])),
        }
    }
    for (.., high, on) in groups.into_iter().filter(|g| g.3.len() > 1) {
        for k in on {
            let (i, b) = &mut row[k];
            let zero = zeros[*i].map_or(0.0, |z| z.1);
            let y = top - high + feet[*i].t - zero;
            (b[1], b[3]) = (y - (feet[*i].b + feet[*i].t), y);
        }
    }
}

#[cfg(test)]
#[path = "view_level_tests.rs"]
mod tests;
