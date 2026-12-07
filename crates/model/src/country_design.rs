// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Railing and stair defaults of the project's country, for the tools and the AI alike. The
//! country's numbers are limits (guard height and infill gap, riser, going, the 2R+G stride): a
//! limit is the project's own, else the country's (`data/country/building`: unconditional, else for
//! dwellings), else its norm pack's (`data/norms/packs`); each names its norm and clause. A default
//! is the program's comfortable number moved inside those limits, the going set so 2R+G meets the
//! stride the norm recommends (else 63 cm). No country: the program's own. Nothing stored changes.
use crate::checks::norm_pack::PackSet;
use crate::country_profile::CountryValue;
use crate::{Model, RailingHost, RailingSpec, StairSpec};

/// One number and where it is written: norm and clause.
#[derive(Clone, Debug, PartialEq)]
pub struct Sourced {
    pub value: f64,
    pub source: String,
}

/// The country's limits; the defaults come from its methods.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesignDefaults {
    pub guard_height: Option<Sourced>,
    /// Clear opening between balusters.
    pub guard_gap: Option<Sourced>,
    pub riser_max: Option<Sourced>,
    pub riser_min: Option<Sourced>,
    pub going_min: Option<Sourced>,
    /// Least and most 2 risers + going.
    pub stride: Option<(f64, f64, String)>,
    /// The 2R+G the norm recommends.
    pub stride_rec: Option<Sourced>,
}

/// The program's own numbers, where a country states none.
const RISER: f64 = 0.18;
const STRIDE: f64 = 0.63;
const HEIGHT: f64 = 0.9;
const GAP: f64 = 0.1;

fn num(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && *x > 0.0)
}

fn val(s: &Option<Sourced>) -> Option<f64> {
    s.as_ref().map(|s| s.value)
}

impl DesignDefaults {
    /// The riser a new stair aims at: the program's, below the country's highest and above its least.
    pub fn riser(&self) -> f64 {
        let r = val(&self.riser_max).map_or(RISER, |m| RISER.min(m));
        val(&self.riser_min).map_or(r, |m| r.max(m))
    }

    /// The going a new stair takes: 2R+G at the recommended stride (else 63 cm, kept inside the
    /// stride's limits), never below the least going.
    pub fn going(&self) -> f64 {
        let r = self.riser();
        let (lo, hi) = self.stride.as_ref().map_or((0.0, f64::MAX), |(lo, hi, _)| (*lo, *hi));
        let sum = val(&self.stride_rec).unwrap_or(STRIDE).clamp(lo, hi);
        let g = sum - 2.0 * r;
        val(&self.going_min).map_or(g, |m| g.max(m))
    }

    /// The height of a new railing: the program's, raised to the country's least.
    pub fn height(&self) -> f64 {
        val(&self.guard_height).map_or(HEIGHT, |m| HEIGHT.max(m))
    }

    /// The clear gap of a new railing: the program's, narrowed to the country's widest.
    pub fn gap(&self) -> f64 {
        val(&self.guard_gap).map_or(GAP, |m| GAP.min(m))
    }

    /// Where a riser, going, guard height and gap break a limit: the limit's source, or `None`.
    pub fn breaks(&self, riser: f64, going: f64, height: f64, gap: f64) -> Option<String> {
        const E: f64 = 1e-9;
        let over = |s: &Option<Sourced>, x: f64, most: bool| {
            s.as_ref().filter(|s| if most { x > s.value + E } else { x < s.value - E }).map(|s| s.source.clone())
        };
        let stride = self.stride.as_ref().filter(|(lo, hi, _)| {
            let sum = 2.0 * riser + going;
            sum < lo - E || sum > hi + E
        });
        over(&self.riser_max, riser, true)
            .or_else(|| over(&self.riser_min, riser, false))
            .or_else(|| over(&self.going_min, going, false))
            .or_else(|| over(&self.guard_height, height, false))
            .or_else(|| over(&self.guard_gap, gap, true))
            .or_else(|| stride.map(|s| s.2.clone()))
    }
}

impl Model {
    /// The defaults of the project's country; all `None` without a country.
    pub fn design_defaults(&self) -> DesignDefaults {
        let mut out = DesignDefaults::default();
        if self.project_country().unwrap_or_default().is_empty() {
            return out;
        }
        let set = PackSet::embedded();
        let pack = self.effective_norm_pack(&set, "en", None).ok().and_then(|id| set.resolve(&id).ok());
        // the project's own, else the unconditional, else the dwelling one (a new project's
        // default); a gap takes the smallest of all, every country names the same 10 cm
        let own = |key: &str| -> Option<Sourced> {
            let f = self.country_field(key).ok()?;
            let ok = |v: &&CountryValue| v.value.as_num().is_some_and(|x| x.is_finite() && x > 0.0);
            let house = |v: &&CountryValue| v.applies == "dwelling" || v.typology.iter().any(|t| t == "house");
            let v = if key == "guard.gap_max" {
                f.values.iter().filter(ok).min_by(|a, b| a.value.as_num().unwrap_or(0.0).total_cmp(&b.value.as_num().unwrap_or(0.0)))
            } else {
                f.plain().filter(ok).or_else(|| f.values.iter().filter(ok).find(|v| v.applies == "dwelling")).or_else(|| f.values.iter().filter(ok).find(house))
            }?;
            let src = v.source.as_ref().map_or_else(|| "project's own value".to_string(), |s| s.title.clone());
            let when = if v.applies.is_empty() { String::new() } else { format!(" ({})", v.applies) };
            Some(Sourced { value: v.value.as_num()?, source: format!("{src}, {}{when}", v.clause) })
        };
        let packed = |key: &str| -> Option<Sourced> {
            let p = pack.as_ref()?;
            let (v, cite) = p.dim_cite(key)?;
            Some(Sourced { value: num(&v)?, source: cite })
        };
        let pick = |keys: &[&str]| keys.iter().find_map(|k| own(k)).or_else(|| keys.iter().find_map(|k| packed(k)));
        out.guard_height = pick(&["guard.height_min"]);
        out.guard_gap = pick(&["guard.gap_max"]);
        out.riser_max = pick(&["stair.riser_max"]);
        out.riser_min = pick(&["stair.riser_min"]);
        out.going_min = pick(&["stair.tread_min", "stair.going_min"]);
        out.stride_rec = own("stair.step_sum_rec");
        out.stride = match (own("stair.step_sum_min"), own("stair.step_sum_max")) {
            (Some(lo), Some(hi)) if lo.value < hi.value => Some((lo.value, hi.value, lo.source)),
            _ => pack.as_ref().and_then(|p| {
                let (v, cite) = p.dim_cite("stair.step_rule")?;
                let (lo, hi) = (num(v.get(0)?)?, num(v.get(1)?)?);
                (lo < hi).then_some((lo, hi, cite))
            }),
        };
        out
    }

    /// A railing as the tools and the AI place it: the program's, inside the country's guard
    /// height and infill gap.
    pub fn country_railing(&self, level: i64, host: RailingHost) -> RailingSpec {
        let mut s = RailingSpec::new(level, host);
        if self.project_country().unwrap_or_default().is_empty() {
            return s;
        }
        let d = self.design_defaults();
        s.height = d.height().clamp(0.3, 3.0);
        s.baluster_spacing = d.gap().clamp(0.01, 1.0) + s.baluster;
        s
    }

    /// A straight stair as the tools and the AI place it: riser and going inside the country's limits.
    pub fn country_stair(&self, level: i64, top_level: i64, origin: (f64, f64), angle: f64) -> StairSpec {
        let mut s = StairSpec::straight(level, top_level, origin, angle);
        if self.project_country().unwrap_or_default().is_empty() {
            return s;
        }
        let d = self.design_defaults();
        s.max_riser = d.riser().clamp(0.05, 0.5);
        s.tread = Some(d.going().clamp(0.05, 1.0));
        s
    }
}

#[cfg(test)]
#[path = "country_design_tests.rs"]
mod tests;
