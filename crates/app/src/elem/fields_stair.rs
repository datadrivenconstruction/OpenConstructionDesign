// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The stair editor's values of the element API: the riser count, the railings along the
//! edges, and the code checks the context bar shows live. The bar and the assistant's
//! `elem_set` write through these setters, so each change is one undo step.

use super::{bad, read};
use ddc_model::{Error, Model, RailingHost, RailingSpec};

/// The words of `railings`.
pub const RAILINGS: &str = "none, left, right or both: railings along the stair edges, left in the walking direction";
pub const RAILING_WORDS: [&str; 4] = ["none", "left", "right", "both"];

/// Highest riser and least going (m), the least clear width and the 2R + T band the checks
/// measure against: common residential limits, not one country's code.
pub const RISER_MAX: f64 = 0.19;
pub const TREAD_MIN: f64 = 0.26;
pub const WIDTH_MIN: f64 = 0.9;
pub const RISERS_MAX: usize = 60;

/// One undo step: inside the caller's step when one is open (the bar, an AI plan), else its own.
fn one_step(m: &mut Model, kind: &str, f: impl FnOnce(&mut Model) -> Result<(), Error>) -> Result<(), Error> {
    if m.sql().is_autocommit() {
        m.atomic(kind, f)
    } else {
        f(m)
    }
}

pub fn risers_get(m: &Model, id: i64) -> Result<String, Error> {
    if let Ok(q) = m.stair_quantities(id) {
        return Ok(q.risers.to_string());
    }
    // one that cannot be built: the count its height asks for, to be changed here
    let (h, s) = (m.stair_rise(id)?, m.stair(id)?);
    if h > 0.0 && s.max_riser > 0.0 {
        return Ok(((h / s.max_riser - 1e-9).ceil() as i64).to_string());
    }
    bad("risers: the top of the stair is not above its base")
}

/// Sets the highest riser so the stair's height splits into exactly `n` risers.
pub fn risers_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let n: i64 = read(t)?;
    if n < 1 || n as usize > RISERS_MAX {
        return bad(format!("risers: give a whole number from 1 to {RISERS_MAX}"));
    }
    let h = m.stair_rise(id)?;
    let mut s = m.stair(id)?;
    // rounded up to a micrometre: the height over it stays just under n, so the stair takes n
    s.max_riser = (h / n as f64 * 1e6).ceil() / 1e6;
    m.update_stair(id, &s)
}

/// Railing ids on the stair's left (0) and right (1) edge.
pub fn sides(m: &Model, id: i64) -> Result<[Option<i64>; 2], Error> {
    let mut out = [None, None];
    let mut st = m.sql().prepare_cached("SELECT id, side FROM railing WHERE stair=?1 ORDER BY id")?;
    for r in st.query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (rid, side) = r?;
        if let Some(slot) = out.get_mut(side as usize) {
            slot.get_or_insert(rid);
        }
    }
    Ok(out)
}

pub fn railings_get(m: &Model, id: i64) -> Result<String, Error> {
    Ok(match sides(m, id)? {
        [None, None] => "none",
        [Some(_), None] => "left",
        [None, Some(_)] => "right",
        [Some(_), Some(_)] => "both",
    }
    .into())
}

/// Adds or removes the railings that follow the stair; a new one copies the kept one's sizes.
pub fn railings_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let w = t.trim().trim_matches('"').to_ascii_lowercase();
    let want = match w.as_str() {
        "none" => [false, false],
        "left" => [true, false],
        "right" => [false, true],
        "both" => [true, true],
        _ => return bad(format!("railings: not a value: '{w}'; give {RAILINGS}")),
    };
    let have = sides(m, id)?;
    if have.map(|h| h.is_some()) == want {
        return Ok(());
    }
    let level = m.stair(id)?.level;
    let tpl = match have.iter().flatten().next() {
        Some(&r) => m.railing(r)?,
        None => m.country_railing(level, RailingHost::Stair { stair: id, side: 0 }),
    };
    one_step(m, "stair_railings", |m| {
        for side in 0..2u8 {
            match (have[side as usize], want[side as usize]) {
                (Some(r), false) => m.delete_railing(r)?,
                (None, true) => {
                    m.add_railing(&RailingSpec { level, host: RailingHost::Stair { stair: id, side }, ..tpl.clone() })?;
                }
                _ => {}
            }
        }
        Ok(())
    })
}

/// One code check of a stair: the i18n keys of what it measures, the value, the limit, pass.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub key: &'static str,
    /// What the limit is, with `{limit}`.
    pub tip: &'static str,
    pub value: f64,
    pub limit: f64,
    pub ok: bool,
}

/// Riser, going, 2R + T, width and landing of stair `id` against the limits above.
pub fn checks(m: &Model, id: i64) -> Result<Vec<Check>, Error> {
    let s = m.stair(id)?;
    let q = m.stair_quantities(id)?;
    let lay = m.stair_layout(id)?;
    let c = |key, tip, value: f64, limit: f64, ok: bool| Check { key, tip, value, limit, ok };
    let mut out = vec![
        c("stair.check.riser", "stair.check.riser_tip", q.riser, RISER_MAX, q.riser <= RISER_MAX + 1e-9),
        c("stair.check.tread", "stair.check.tread_tip", q.tread, TREAD_MIN, q.tread >= TREAD_MIN - 1e-9),
    ];
    let (lo, hi) = ddc_geom::stair::COMFORT;
    out.push(c("stair.check.comfort", "stair.check.comfort_tip", q.comfort, hi, (lo - 1e-9..=hi + 1e-9).contains(&q.comfort)));
    out.push(c("stair.check.width", "stair.check.width_tip", s.width, WIDTH_MIN, s.width >= WIDTH_MIN - 1e-9));
    if !lay.landings.is_empty() {
        // a landing at least as deep as the flight is wide
        let depth = if matches!(s.shape, ddc_model::StairShape::U { .. }) { lay.landing_depth } else { s.width };
        out.push(c("stair.check.landing", "stair.check.landing_tip", depth, s.width, depth >= s.width - 1e-9));
    }
    Ok(out)
}
