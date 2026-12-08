// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Reference plane (RP): two clicks; named "<localized tool name> N".

use super::{tup, Active, Rec};
use ddc_geom::V2;
use ddc_model::{Error, Model};

pub fn rec(a: &Active, p: V2, q: V2) -> Result<Rec, String> {
    let (p, q) = (tup(p), tup(q));
    let base = a.t("tool.refplane");
    Ok(Rec::new("refplane", move |m| {
        place(m, &base, p, q)?;
        Ok(1)
    }))
}

/// The plane the tool places, named "`base` N"; the AI places an unnamed plane here too.
pub(crate) fn place(m: &mut Model, base: &str, p: (f64, f64), q: (f64, f64)) -> Result<i64, Error> {
    let n = m.ref_planes()?.len() + 1;
    m.add_ref_plane(&format!("{base} {n}"), p, q)
}
