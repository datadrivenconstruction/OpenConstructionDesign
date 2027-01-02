// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stair (ST): click = flight start, click = flight end; preview "N risers of M";
//! alignment line centre/left/right; "Auto railing" — both edges in the same write.

use super::{commit, tup, Active, Opts, Rec};
use crate::editor::Editor;
use ddc_geom::stair::{Shape as StairShape, StairDef, StairError};
use ddc_geom::{v2, V2};
use ddc_model::{RailingHost, RailingSpec, StairSpec};

/// Tread depth of a stair without a project country, m.
pub const TREAD: f64 = 0.28;

/// (risers placed, risers needed in total) for a flight of length `len`.
pub fn count(a: &Active, len: f64) -> (usize, usize) {
    let h = a.above.map_or(3.0, |l| l.1 - a.elevation);
    let total = (h / a.opts.max_riser - 1e-9).ceil().max(1.0) as usize;
    let placed = ((len / a.opts.tread).floor() as usize + 1).min(total);
    (placed, total)
}

/// Riser counts offered for a height `h`: risers of 0.10 to 0.24 m, and always the count `now`.
pub fn riser_counts(h: f64, now: usize) -> (usize, usize) {
    let lo = (h / 0.24 - 1e-9).ceil().max(1.0) as usize;
    let hi = ((h / 0.10 + 1e-9).floor() as usize).min(crate::elem::fields::stair::RISERS_MAX);
    (lo.min(now), hi.max(now))
}

/// Splits the height `h` into `n` risers. The going stays `going` where 2R + T allows it, else it
/// is the one of the rule.
pub fn set_risers(o: &mut Opts, h: f64, n: usize, going: f64) {
    let r = h / n.max(1) as f64;
    // rounded up to a micrometre, so that the count is exactly `n`
    o.max_riser = (r * 1e6).ceil() / 1e6;
    let (lo, hi) = ddc_geom::stair::COMFORT;
    o.tread = if (lo..=hi).contains(&(2.0 * r + going)) { going } else { ddc_geom::stair::COMFORT_TARGET - 2.0 * r };
}

/// A riser count is chosen for one stair: the next starts with the usual steps again.
pub fn next(a: &mut Active) {
    (a.opts.max_riser, a.opts.tread) = a.steps;
}

/// Riser and tread over the height `h` for the option bar, and whether the tread is less than the
/// one a stair starts with, which is then named too.
pub fn steps_text(a: &Active, h: f64, u: crate::units::Units) -> (String, bool) {
    let len = |v: f64| crate::units::format_length(v, u);
    let riser = h / count(a, 0.0).1 as f64;
    let narrow = a.opts.tread < a.steps.1 - 1e-6;
    let least = if narrow { format!(" < {}", len(a.steps.1)) } else { String::new() };
    let text = format!("{} {}, {} {}{least}", a.t("stair.riser"), len(riser), a.t("geom.tread"), len(a.opts.tread));
    (text, narrow)
}

/// Midpoint of the bottom riser along the alignment line.
pub fn origin(a: &Active, p: V2, q: V2) -> V2 {
    let d = q - p;
    let l = d.len().max(1e-9);
    let left = v2(-d.y / l, d.x / l);
    let w = a.opts.width / 2.0;
    match a.opts.just {
        1 => p - left * w,
        2 => p + left * w,
        _ => p,
    }
}

/// Space turned a straight stair round: it keeps its place and climbs towards the first click.
pub fn turned(a: &Active) -> bool {
    a.flip && !is_multi(a)
}

/// Length of a straight stair in plan, m.
pub fn full_run(a: &Active, len: f64) -> f64 {
    count(a, len).1.saturating_sub(1) as f64 * a.opts.tread
}

pub fn spec(a: &Active, p: V2, q: V2) -> Option<StairSpec> {
    let (top, _) = a.above?;
    let (mut d, mut at) = (q - p, origin(a, p, q));
    if turned(a) {
        let len = d.len();
        at = at + d * (full_run(a, len) / len.max(1e-9));
        d = p - q;
    }
    let mut s = StairSpec::straight(a.level, top, tup(at), d.y.atan2(d.x));
    s.width = a.opts.width;
    s.max_riser = a.opts.max_riser;
    s.tread = Some(a.opts.tread);
    Some(s)
}

/// The stair the next click at `to` makes, as it will stand.
pub fn drafted(ed: &Editor, a: &Active, to: V2) -> Option<ddc_geom::stair::Stair> {
    let s = match a.pts[..] {
        [p] if !is_multi(a) && (to - p).len() > 1e-6 => spec(a, p, to)?,
        [p, c] if is_multi(a) => multi_spec(a, p, c, to).ok()?,
        _ => return None,
    };
    ed.model.stair_layout_as(&s).ok()
}

pub fn rec(a: &Active, p: V2, q: V2) -> Result<Rec, String> {
    let s = spec(a, p, q).ok_or_else(|| a.t("tool.err.no_level_above"))?;
    Ok(record(a, s))
}

/// One undo step: the stair, the well it needs in the floor above (when a slab is over its head)
/// and, when enabled, its railings.
fn record(a: &Active, s: StairSpec) -> Rec {
    let (rail, side) = (a.opts.auto_rail, a.opts.rail_side);
    let level = a.level;
    Rec::new("stair", move |m| {
        let id = m.add_stair(&s)?;
        cut_well(m, id);
        if let (true, Some(side)) = (rail, side.checked_sub(1)) {
            let one = m.country_railing(level, RailingHost::Stair { stair: id, side });
            m.add_railing(&one)?;
            return Ok(2);
        }
        if rail {
            let tpl = m.country_railing(level, RailingHost::Stair { stair: id, side: 0 });
            m.add_stair_railings(id, &tpl)?;
            return Ok(2);
        }
        Ok(1)
    })
}

thread_local! {
    static NO_WELL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// A stair under a floor with no opening is still a stair: a failed cut leaves it as drawn and
/// is said after the step (see [`take_no_well`]).
fn cut_well(m: &mut ddc_model::Model, stair: i64) {
    use crate::fault::Said as _;
    if let Err(e) = m.cut_stair_well(stair, ddc_model::WELL_MARGIN) {
        NO_WELL.with(|w| *w.borrow_mut() = Some(e.in_words()));
    }
}

/// Why the last stair got no opening, once.
pub(crate) fn take_no_well() -> Option<String> {
    NO_WELL.with(|w| w.borrow_mut().take())
}

/// What to say about the stair just placed when a floor or a ceiling still covers it.
pub fn covered_note(m: &ddc_model::Model, a: &Active) -> Option<String> {
    let id = m.last_stair().ok()??;
    let (_, by) = m.stairs_blocked(&[id]).ok()?.pop()?;
    let by: Vec<String> = by.iter().map(|(t, i)| format!("{t}:{i}")).collect();
    Some(a.cat.tf("ai.check.stair_headroom_blocked", &[("0", &by.join(", "))]))
}

/// L and U shapes take three clicks.
pub fn is_multi(a: &Active) -> bool {
    a.opts.stair_shape != 0
}

fn cross(d: V2, v: V2) -> f64 {
    d.x * v.y - d.y * v.x
}

/// Risers of the first flight for a run `p`..`c`, checked against the total.
fn first_flight(a: &Active, p: V2, c: V2) -> Result<usize, String> {
    if a.above.is_none() {
        return Err(a.t("tool.err.no_level_above"));
    }
    let len = (c - p).len();
    let k1 = (len / a.opts.tread + 1e-9).floor() as usize + 1;
    let total = count(a, len).1;
    if k1 < 2 || k1 + 2 > total {
        return Err(a.cat.tf(
            "tool.stair.err_split",
            &[("n", &k1.to_string()), ("m", &total.to_string())],
        ));
    }
    Ok(k1)
}

/// Spec of an L or U stair from start `p`, flight end `c`, and the side click `q`.
pub fn multi_spec(a: &Active, p: V2, c: V2, q: V2) -> Result<StairSpec, String> {
    let k1 = first_flight(a, p, c)?;
    let (top, _) = a.above.ok_or_else(|| a.t("tool.err.no_level_above"))?;
    let d = c - p;
    let left = cross(d, q - c) > 0.0;
    let mut s = StairSpec::straight(a.level, top, tup(origin(a, p, c)), d.y.atan2(d.x));
    s.width = a.opts.width;
    s.max_riser = a.opts.max_riser;
    s.tread = Some(a.opts.tread);
    s.landing = a.opts.landing;
    let first = Some(k1);
    s.shape = if a.opts.stair_shape == 2 {
        StairShape::U {
            left,
            first,
            gap: a.opts.gap,
        }
    } else {
        StairShape::L { left, first }
    };
    Ok(s)
}

/// Preview geometry: outlines of flights and landings, risers per flight, total.
pub struct Multi {
    pub rings: Vec<Vec<V2>>,
    pub risers: Vec<usize>,
    pub total: usize,
}

pub fn multi_layout(a: &Active, p: V2, c: V2, q: V2) -> Result<Multi, String> {
    let s = multi_spec(a, p, c, q)?;
    let top = a.above.map_or(a.elevation, |l| l.1);
    let def = StairDef {
        origin: v2(s.origin.0, s.origin.1),
        angle: s.angle,
        base_z: a.elevation,
        height: top - a.elevation,
        width: s.width,
        max_riser: s.max_riser,
        tread: s.tread,
        landing: s.landing,
        thickness: s.thickness,
        stringer: s.stringer,
        shape: s.shape,
    };
    let st = def.layout().map_err(|e| match e {
        StairError::Comfort { .. } => a.t("tool.stair.err_comfort"),
        StairError::Split { first, total } => a.cat.tf(
            "tool.stair.err_split",
            &[("n", &first.to_string()), ("m", &total.to_string())],
        ),
        StairError::Input(_) => a.t("tool.stair.err_input"),
    })?;
    let mut rings: Vec<Vec<V2>> = st.flights.iter().map(|f| f.ring(st.tread)).collect();
    rings.extend(st.landings.iter().map(|l| l.ring.clone()));
    Ok(Multi {
        rings,
        risers: st.flights.iter().map(|f| f.risers).collect(),
        total: st.risers,
    })
}

/// Click for L/U: the second click fixes the first flight (refused when too short),
/// the third picks the side and commits.
pub fn click_multi(ed: &mut Editor, a: &mut Active, q: V2) {
    let Some(&p0) = a.pts.first() else {
        a.pts.push(q);
        return;
    };
    if (q - *a.pts.last().unwrap_or(&p0)).len() < crate::wall_tool::MIN_LEN {
        ed.status = Some(a.t("tool.err.short"));
        return;
    }
    if a.pts.len() == 1 {
        match first_flight(a, p0, q) {
            Ok(_) => a.pts.push(q),
            Err(m) => ed.status = Some(m),
        }
        return;
    }
    let c = a.pts[1];
    let r = multi_spec(a, p0, c, q).map(|s| record(a, s));
    if commit(ed, a, r) {
        a.pts.clear();
        next(a);
    }
}

#[cfg(test)]
mod well_tests {
    #[test]
    fn a_failed_opening_is_kept_to_be_said() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        super::take_no_well();
        super::cut_well(&mut ed.model, 987_654);
        assert!(super::take_no_well().is_some());
        assert!(super::take_no_well().is_none());
    }
}
