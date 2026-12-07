// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The railing editor's reads: the guard checks the context bar shows live, and the stairs a
//! selection of railings follows. Values are written through the element API like any other.

use super::stair::Check;
use ddc_model::{Error, Model, RailingHost};

/// Lowest guard height and widest clear gap between balusters (m): the common residential
/// limits (a 110 mm sphere must not pass), not one country's code.
pub const GUARD_MIN: f64 = 0.9;
pub const GAP_MAX: f64 = 0.11;

/// Height and baluster gap of the railings `ids`: the lowest guard and the widest gap.
pub fn checks(m: &Model, ids: &[i64]) -> Result<Vec<Check>, Error> {
    let (mut h, mut gap) = (f64::INFINITY, 0.0_f64);
    for &id in ids {
        let s = m.railing(id)?;
        h = h.min(s.height);
        gap = gap.max(s.baluster_spacing - s.baluster);
    }
    if ids.is_empty() {
        return Ok(vec![]);
    }
    Ok(vec![
        Check { key: "railing.check.height", tip: "railing.check.height_tip", value: h, limit: GUARD_MIN, ok: h >= GUARD_MIN - 1e-9 },
        Check { key: "railing.check.gap", tip: "railing.check.gap_tip", value: gap, limit: GAP_MAX, ok: gap <= GAP_MAX + 1e-9 },
    ])
}

/// The stairs (each once) when every railing of `ids` follows a stair; none otherwise.
pub fn host_stairs(m: &Model, ids: &[i64]) -> Vec<i64> {
    let mut out: Vec<i64> = vec![];
    for &id in ids {
        match m.railing(id).map(|s| s.host) {
            Ok(RailingHost::Stair { stair, .. }) => {
                if !out.contains(&stair) {
                    out.push(stair);
                }
            }
            _ => return vec![],
        }
    }
    out
}
