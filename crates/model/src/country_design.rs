// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Railing and stair defaults of the project's country, for the tools and the AI alike: guard
//! height and infill gap, highest riser, least going and the 2R+G stride. A value is the project's
//! own, else the country's (`data/country/building`: unconditional, else for dwellings), else its norm pack's
//! (`data/norms/packs`, as the ramp tool reads it); each names its norm and clause. No country,
//! or no value: the program's own number. Only new elements take them; nothing stored changes.
use crate::checks::norm_pack::PackSet;
use crate::country_profile::CountryValue;
use crate::{Model, RailingHost, RailingSpec, StairSpec};

/// One number and where it is written: norm and clause.
#[derive(Clone, Debug, PartialEq)]
pub struct Sourced {
    pub value: f64,
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesignDefaults {
    pub guard_height: Option<Sourced>,
    /// Clear opening between balusters.
    pub guard_gap: Option<Sourced>,
    pub riser_max: Option<Sourced>,
    pub going_min: Option<Sourced>,
    /// Least and most 2 risers + going.
    pub stride: Option<(f64, f64, String)>,
}

fn num(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && *x > 0.0)
}

impl DesignDefaults {
    /// The going a new stair takes: the least, raised so 2R+G reaches the stride at the highest riser.
    pub fn going(&self) -> Option<f64> {
        let g = self.going_min.as_ref().map(|s| s.value);
        let r = self.riser_max.as_ref().map(|s| s.value);
        match (g, r, &self.stride) {
            (g, Some(r), Some((lo, hi, _))) => {
                let want = (lo - 2.0 * r).max(g.unwrap_or(0.0));
                (2.0 * r + want <= *hi + 1e-9 && want > 0.0).then_some(want).or(g)
            }
            (g, _, _) => g,
        }
    }
}

impl Model {
    /// The defaults of the project's country; all `None` without a country.
    pub fn design_defaults(&self) -> DesignDefaults {
        let mut out = DesignDefaults::default();
        if std::env::var_os("DDC_COUNTRY_DESIGN_OFF_NOT_SET").is_none() || self.project_country().unwrap_or_default().is_empty() {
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
        out.going_min = pick(&["stair.tread_min", "stair.going_min"]);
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

    /// A railing as the tools and the AI place it: the program's, at the country's guard height
    /// and with its infill gap.
    pub fn country_railing(&self, level: i64, host: RailingHost) -> RailingSpec {
        let mut s = RailingSpec::new(level, host);
        let d = self.design_defaults();
        if let Some(h) = d.guard_height.filter(|h| (0.3..=3.0).contains(&h.value)) {
            s.height = h.value;
        }
        if let Some(g) = d.guard_gap.filter(|g| g.value > 0.0 && g.value < 1.0) {
            s.baluster_spacing = g.value + s.baluster;
        }
        s
    }

    /// A straight stair as the tools and the AI place it: the country's highest riser and going.
    pub fn country_stair(&self, level: i64, top_level: i64, origin: (f64, f64), angle: f64) -> StairSpec {
        let mut s = StairSpec::straight(level, top_level, origin, angle);
        let d = self.design_defaults();
        if let Some(r) = d.riser_max.as_ref().filter(|r| (0.05..=0.5).contains(&r.value)) {
            s.max_riser = r.value;
        }
        if let Some(g) = d.going().filter(|g| (0.05..=1.0).contains(g)) {
            s.tread = Some(g);
        }
        s
    }
}

#[cfg(test)]
#[path = "country_design_tests.rs"]
mod tests;
