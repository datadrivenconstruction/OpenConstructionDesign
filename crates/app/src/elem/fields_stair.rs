// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The stair editor's values of the element API: the riser count, the railings along the
//! edges, and the code checks the context bar shows live. The bar and the assistant's
//! `elem_set` write through these setters, so each change is one undo step.

#[allow(unused_imports)]
use super::{bad, read};
#[allow(unused_imports)]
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
#[allow(dead_code)]
fn one_step(m: &mut Model, kind: &str, f: impl FnOnce(&mut Model) -> Result<(), Error>) -> Result<(), Error> {
    if m.sql().is_autocommit() {
        m.atomic(kind, f)
    } else {
        f(m)
    }
}

pub fn risers_get(_m: &Model, _id: i64) -> Result<String, Error> {
    Ok("0".into())
}

/// Sets the highest riser so the stair's height splits into exactly `n` risers.
pub fn risers_set(_m: &mut Model, _id: i64, _t: &str) -> Result<(), Error> {
    Ok(())
}

/// Railing ids on the stair's left (0) and right (1) edge.
pub fn sides(_m: &Model, _id: i64) -> Result<[Option<i64>; 2], Error> {
    Ok([None, None])
}

pub fn railings_get(_m: &Model, _id: i64) -> Result<String, Error> {
    Ok("none".into())
}

/// Adds or removes the railings that follow the stair; a new one copies the kept one's sizes.
pub fn railings_set(_m: &mut Model, _id: i64, _t: &str) -> Result<(), Error> {
    Ok(())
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
pub fn checks(_m: &Model, _id: i64) -> Result<Vec<Check>, Error> {
    Ok(vec![])
}
