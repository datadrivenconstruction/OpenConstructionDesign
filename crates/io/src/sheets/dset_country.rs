// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the country of the project asks of a drawing set: the coarsest scale of its views (no
//! country, nothing asked); and the north arrow, which stands on every plan of a set.

use ddc_geom::pm::Pm;
use ddc_model::country_profile::Val;
use ddc_model::Model;

use super::set::Ctx;
use super::{arc_pts, text_w, Pen, SheetError, TITLES};

/// Coarsest scale denominators the country allows; None: any.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Limits {
    pub plan: Option<f64>,
    pub section: Option<f64>,
    pub elevation: Option<f64>,
}

impl Limits {
    pub fn of(m: &Model) -> Result<Limits, SheetError> {
        Ok(Limits {
            plan: coarsest(m, "plan.scale")?,
            section: coarsest(m, "section.scale")?,
            elevation: coarsest(m, "elevation.scale")?,
        })
    }

    pub fn any(&self) -> bool {
        self.plan.or(self.section).or(self.elevation).is_some()
    }

    /// The limit of a set's sections and elevations, which share one scale.
    pub fn views(&self, sections: bool, elevations: bool) -> Option<f64> {
        let s = self.section.filter(|_| sections);
        let e = self.elevation.filter(|_| elevations);
        s.into_iter().chain(e).reduce(f64::min)
    }
}

/// `scales` not coarser than `limit`; none of them: the limit itself.
pub(super) fn within(scales: Vec<f64>, limit: Option<f64>) -> Vec<f64> {
    let Some(x) = limit else {
        return scales;
    };
    let fine: Vec<f64> = scales.into_iter().filter(|&s| s <= x).collect();
    if fine.is_empty() {
        vec![x]
    } else {
        fine
    }
}

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

/// Denominator of a scale field that says "this scale or finer".
fn coarsest(m: &Model, key: &str) -> Result<Option<f64>, SheetError> {
    let f = m.country_field(key).map_err(me)?;
    Ok(f.plain()
        .filter(|v| v.bound == ">=")
        .and_then(|v| v.value.as_word())
        .and_then(|w| w.strip_prefix("1:"))
        .and_then(|d| d.parse().ok())
        .filter(|d: &f64| *d > 0.0))
}

/// The north arrow of a plan: degrees from the paper's top, counter-clockwise, and its letter.
#[derive(Clone, Debug, PartialEq)]
pub struct North {
    pub deg: f64,
    pub letter: String,
}

impl North {
    /// The arrow of the floor plans: every plan `of_set` has one; a sheet made by hand only where
    /// the project's country asks for it.
    pub(super) fn of(m: &Model, standard: &str, ctx: &Ctx, of_set: bool) -> Result<Option<North>, SheetError> {
        if !of_set {
            let f = m.country_field("north.on").map_err(me)?;
            match f.plain().map(|v| &v.value) {
                Some(Val::List(l)) if l.iter().any(|s| s == "floor_plan") => {}
                _ => return Ok(None),
            }
        }
        Ok(Some(North {
            deg: m.site().map_err(me)?.north_deg,
            letter: super::anno_fmt(standard, Some(ctx.text)).north,
        }))
    }
}

/// Arrow circle radius, letter height and gap to what stands left of it, mm.
const R: f64 = 5.0;
const LETTER: f64 = 2.5;
const SPACE: f64 = 6.0;

/// The arrow past `right`, its highest point under `top`.
pub(super) fn draw_north(pen: &mut Pen, right: f64, top: f64, n: &North) {
    let reach = R + 1.0 + LETTER;
    let letter_w = text_w(&n.letter, LETTER);
    let side = reach.max(R + 1.0 + letter_w);
    let c = [right + SPACE + side, top - reach - 1.0];
    let (s, k) = n.deg.to_radians().sin_cos_p();
    // along the arrow, and to its right
    let at = |u: f64, v: f64| [c[0] - s * u + k * v, c[1] + k * u + s * v];
    pen.line(arc_pts(c, R, 0.0, 360.0), true, 0.25, TITLES);
    pen.line(vec![at(-R, 0.0), at(R, 0.0)], false, 0.25, TITLES);
    pen.fill(vec![vec![at(R, 0.0), at(-R * 0.4, R * 0.45), at(0.0, 0.0)]], 0, TITLES);
    pen.line(vec![at(R, 0.0), at(0.0, 0.0), at(-R * 0.4, -R * 0.45)], true, 0.25, TITLES);
    let mid = at(R + 1.0 + LETTER.max(letter_w) / 2.0, 0.0);
    pen.text([mid[0] - letter_w / 2.0, mid[1] - LETTER / 2.0], LETTER, 0.0, &n.letter, TITLES);
}
