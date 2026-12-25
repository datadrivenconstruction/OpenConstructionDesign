// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `DDC_WallTop`: which roof a wall follows, taken only while the body in the file still has the
//! stated place and top.

use std::collections::HashMap;

use super::PWall;

pub(super) const SET: &str = "DDC_WallTop";
const TOL: f64 = 2e-3;

type Line = Vec<(f64, f64)>;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct WallTop {
    /// Id of the roof in the file that was exported.
    pub roof: Option<i64>,
    /// `wall.top_auto`.
    pub auto: i64,
    pub top: Option<Line>,
    pub core: Option<Line>,
}

/// Height of the line at `u`; flat past its ends.
fn at(t: &[(f64, f64)], u: f64) -> f64 {
    if u <= t[0].0 {
        return t[0].1;
    }
    for w in t.windows(2) {
        if u <= w[1].0 && w[1].0 > w[0].0 {
            return w[0].1 + (w[1].1 - w[0].1) * (u - w[0].0) / (w[1].0 - w[0].0);
        }
    }
    t[t.len() - 1].1
}

/// The upper edges of two sets of lines agree between the axis ends.
pub(super) fn same(a: &[&[(f64, f64)]], b: &[&[(f64, f64)]], length: f64) -> bool {
    if a.is_empty() || b.is_empty() || a.iter().chain(b).any(|t| t.is_empty()) {
        return false;
    }
    let mut us: Vec<f64> = a.iter().chain(b).flat_map(|t| t.iter().map(|p| p.0)).filter(|u| *u > 0.0 && *u < length).collect();
    us.extend([0.0, length]);
    us.sort_by(f64::total_cmp);
    let upper = |s: &[&[(f64, f64)]], u: f64| s.iter().map(|t| at(t, u)).fold(f64::MIN, f64::max);
    // a step has two heights at one u, so only the inside of the stretches is compared
    us.windows(2)
        .filter(|w| w[1] - w[0] > 1e-3)
        .all(|w| [0.05, 0.5, 0.95].iter().map(|f| w[0] + (w[1] - w[0]) * f).all(|u| (upper(a, u) - upper(b, u)).abs() <= TOL))
}

/// The stated top of wall `w` on a level at `elevation`; None when its body is another one.
pub(super) fn stated(w: &PWall, elevation: f64, kv: &HashMap<String, String>) -> Option<WallTop> {
    let axis: Vec<f64> = kv.get("Axis")?.split_whitespace().map(|v| v.parse().ok()).collect::<Option<_>>()?;
    let &[ax, ay, bx, by, base] = axis.as_slice() else { return None };
    let near = |a: f64, b: f64| (a - b).abs() <= TOL;
    if w.bulge != 0.0 || !(near(ax, w.a.0) && near(ay, w.a.1) && near(bx, w.b.0) && near(by, w.b.1)) {
        return None;
    }
    // heights count from the base, which the body of a wall on a slab may have elsewhere
    let lift = base - (elevation + w.base_offset);
    let lift = if lift.abs() <= 1e-6 { 0.0 } else { lift };
    let line = |k: &str| match kv.get(k) {
        Some(t) => {
            let t: Line = ddc_model::parse_top_profile(t)?.into_iter().map(|p| (p.0, p.1 + lift)).collect();
            t.iter().all(|p| p.1 > 0.0).then_some(Some(t))
        }
        None => Some(None),
    };
    let (top, core) = (line("Top")?, line("Core")?);
    match (&top, &w.top) {
        (Some(t), body) => {
            let flat = [(0.0, w.height)];
            let own: Vec<&[(f64, f64)]> = std::iter::once(t.as_slice()).chain(core.as_deref()).collect();
            let length = (w.b.0 - w.a.0).hypot(w.b.1 - w.a.1);
            if !same(&own, &[body.as_deref().unwrap_or(&flat)], length) {
                return None;
            }
        }
        (None, Some(_)) => return None,
        (None, None) => {}
    }
    let auto = kv.get("Auto")?.trim().parse().ok().filter(|a| (0..=2).contains(a))?;
    let roof = match kv.get("Roof") {
        Some(r) => Some(r.trim().parse().ok()?),
        None => None,
    };
    // without its roof only a release by hand means anything
    (roof.is_some() || auto == 2).then_some(WallTop { roof, auto, top, core })
}
