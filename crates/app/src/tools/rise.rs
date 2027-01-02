// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An element whose elevation was changed while it is drawn: what the status line and the preview
//! say about it before the next click, and taking the part already drawn along.

use super::{mep, structx, Active, Kind};
use crate::editor::Editor;
use crate::units::{fmt_num_lang, format_length};
use ddc_geom::V2;

/// Elevations above the level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Rise {
    /// From, to, percent.
    Slope(f64, f64, f64),
    /// A run goes up or down at its last point.
    Riser(f64, f64),
}

const EPS: f64 = 1e-6;

/// What the next click at `cur` would build out of the level plane.
pub(crate) fn of(a: &Active, cur: V2) -> Option<Rise> {
    let p0 = *a.pts.first()?;
    if a.kind.is_run() {
        let at = mep::last_z(a)?;
        if (at - a.opts.z).abs() > EPS {
            return Some(Rise::Riser(at, a.opts.z));
        }
        let path = mep::sloped(&mep::draft(a, cur), a.opts.slope);
        let (from, to) = (path.first()?.2, path.last()?.2);
        let falls = a.opts.slope.abs() > EPS && (from - to).abs() > EPS;
        return falls.then(|| Rise::Slope(from, to, a.opts.slope.abs()));
    }
    let (from, to) = structx::heights(a)?;
    let way = (cur - p0).len();
    let rises = (from - to).abs() > EPS && way > crate::wall_tool::MIN_LEN;
    rises.then(|| Rise::Slope(from, to, (to - from).abs() / way * 100.0))
}

/// "from 3 m to 4 m, slope 25 %" of the running tool, for the status line.
pub fn text(ed: &Editor) -> Option<String> {
    let a = ed.model_tool()?;
    let len = |z: f64| format_length(z, ed.tool.units);
    Some(match of(a, super::shown(ed, a))? {
        Rise::Slope(from, to, pct) => {
            let pct = fmt_num_lang(pct, 1, a.cat.lang);
            a.cat.tf("tool.rise.slope", &[("a", &len(from)), ("b", &len(to)), ("s", &pct)])
        }
        Rise::Riser(from, to) => a.cat.tf("tool.rise.riser", &[("a", &len(from)), ("b", &len(to))]),
    })
}

/// The elevation was changed after a point was set, so the drawn part can follow it.
pub(crate) fn can_lift(a: &Active) -> bool {
    match a.kind {
        Kind::Beam => !a.pts.is_empty() && a.from_z.is_some_and(|z| (z - a.opts.z).abs() > EPS),
        _ => mep::changed(a),
    }
}

/// The part already drawn goes to the elevation of the options: level again, no riser.
pub(crate) fn lift(a: &mut Active) {
    match a.kind {
        Kind::Beam => a.from_z = Some(a.opts.z),
        _ => mep::lift(a),
    }
}
