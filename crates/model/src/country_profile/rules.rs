// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Country values that the model can be measured by, as rules of the norm checker: the chosen
//! pack gets them added, so the assistant and the Checks tab run them as they run its own.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::checks::norm_kinds::{Expr, NormKind};
use crate::checks::norm_pack::{Applies, NormPack, PackCheck, PackRule};
use crate::checks::Severity;

/// Ids of the added rules start with this.
pub const RULE_PREFIX: &str = "country.";
/// Source id of a rule whose number the user typed.
pub const OWN_SOURCE: &str = "country.project";

impl Side {
    /// The sign of a bound on this side.
    pub fn sign(self) -> &'static str {
        match self {
            Side::Min => ">=",
            Side::Max => "<=",
        }
    }
    /// The bound of an entry says the same as the side; an empty one leaves it to the field.
    #[cfg(test)]
    pub(super) fn fits(self, bound: &str) -> bool {
        match self {
            Side::Min => matches!(bound, "" | ">=" | ">"),
            Side::Max => matches!(bound, "" | "<=" | "<"),
        }
    }
}

/// One value as a rule of the checker.
#[derive(Clone, Debug, PartialEq)]
pub struct CountryRule {
    pub id: String,
    pub field: &'static Field,
    pub side: Side,
    pub value: CountryValue,
    pub number: f64,
}

fn kind_of(m: Measure, side: Side, x: f64) -> Option<NormKind> {
    let (min, max) = match side {
        Side::Min => (Some(x), None),
        Side::Max => (None, Some(x)),
    };
    Some(match m {
        Measure::Formula { cat, expr } => {
            NormKind::Formula { cat: cat.into(), expr: Expr::parse(expr).ok()?, min, max }
        }
        Measure::RoomRatio { num, den } => NormKind::RatioElement {
            cat: "room".into(),
            room_kind: vec![],
            num: num.into(),
            den: den.into(),
            min,
            max,
        },
    })
}

/// The model can tell where the value applies: always, or by building type or kind of room.
pub fn checkable(f: &Field, v: &CountryValue) -> bool {
    let narrowed = !v.typology.is_empty() || !v.room_kind.is_empty();
    f.check.is_some() && v.zone.is_empty() && (v.applies.is_empty() || narrowed)
}

/// The check of a kind with its limit taken out, and the limit.
fn split(k: &NormKind) -> Option<(NormKind, Option<f64>, Option<f64>)> {
    let mut bare = k.clone();
    let (min, max) = match &mut bare {
        NormKind::Formula { min, max, .. } | NormKind::RatioElement { min, max, .. } => {
            (min.take(), max.take())
        }
        _ => return None,
    };
    Some((bare, min, max))
}

fn same(a: Option<f64>, b: Option<f64>) -> bool {
    matches!((a, b), (Some(x), Some(y)) if (x - y).abs() < 1e-6)
}

fn covers(theirs: &[String], mine: &[String]) -> bool {
    theirs.is_empty() || !mine.is_empty() && mine.iter().all(|m| theirs.contains(m))
}

/// A verified rule of the pack says the same with the same number, for all `r` is for.
fn already(pack: &NormPack, r: &PackRule) -> bool {
    let PackCheck::Kind(mine) = &r.check else { return false };
    let Some((bare, min, max)) = split(mine) else { return false };
    pack.rules.iter().any(|p| {
        let PackCheck::Kind(k) = &p.check else { return false };
        let Some((b, lo, hi)) = split(k) else { return false };
        let a = &p.applies;
        let open = a.region.is_empty()
            && a.min_floors.is_none()
            && a.max_floors.is_none()
            && a.sprinklered.is_none()
            && a.height_min.is_none()
            && a.height_max.is_none();
        p.verified
            && open
            && b == bare
            && (same(min, lo) || same(max, hi))
            && covers(&a.typology, &r.applies.typology)
            && covers(&a.room_kind, &r.applies.room_kind)
    })
}

fn pack_rule(r: &CountryRule) -> Option<PackRule> {
    let (measure, side) = r.field.check?;
    let check = kind_of(measure, side, r.number)?;
    let kind = match check {
        NormKind::Formula { .. } => "formula",
        _ => "ratio",
    };
    let v = &r.value;
    let unit = r.field.unit;
    let mut text = format!("{} {} {} {unit}", words(r.field.key), side.sign(), r.number);
    if !v.applies.is_empty() {
        text.push_str(&format!(" ({})", words(&v.applies)));
    }
    let raw = serde_json::json!({
        "id": r.id,
        "check": {"kind": kind, "field": r.field.key, "side": side.sign(), "value": r.number},
        "applies": {"typology": v.typology, "room_kind": v.room_kind},
    });
    Some(PackRule {
        id: r.id.clone(),
        pack: if v.origin.is_empty() { "project".into() } else { v.origin.clone() },
        text: BTreeMap::from([("en".to_string(), text)]),
        source: source_id(r),
        clause: v.clause.clone(),
        severity: Severity::Warning,
        applies: Applies {
            typology: v.typology.clone(),
            room_kind: v.room_kind.clone(),
            ..Applies::default()
        },
        kind: kind.into(),
        check: PackCheck::Kind(check),
        unit: unit.into(),
        value: Some(r.number),
        example: false,
        // read in its source, or the user's own
        verified: true,
        depth: 2,
        discipline: "arch".into(),
        raw,
    })
}

fn source_id(r: &CountryRule) -> String {
    match &r.value.source {
        Some(s) => format!("{RULE_PREFIX}{}", s.title),
        None => OWN_SOURCE.into(),
    }
}

/// `stair.riser_max` as words.
fn words(key: &str) -> String {
    key.replace(['.', '_'], " ")
}

impl Model {
    /// The values of the project's country that the model can be measured by.
    pub fn country_rules(&self) -> Result<Vec<CountryRule>, Error> {
        let mut out: Vec<CountryRule> = vec![];
        if self.project_country()?.is_empty() {
            return Ok(out);
        }
        for f in Topic::ALL.into_iter().flat_map(Topic::fields) {
            let Some((_, side)) = f.check else { continue };
            let mut values = self.country_field(f.key)?.values;
            // the user's own number stands instead of the country's
            if values.first().is_some_and(|v| v.layer == Layer::Project) {
                values.truncate(1);
            }
            let mut seen = BTreeSet::new();
            for v in values.into_iter().filter(|v| checkable(f, v)) {
                let Some(number) = v.value.as_num() else { continue };
                let from = if v.origin.is_empty() { "project" } else { v.origin.as_str() };
                let mut id = format!("{RULE_PREFIX}{from}.{}", f.key);
                if !v.applies.is_empty() {
                    id = format!("{id}.{}", v.applies);
                }
                while !seen.insert(id.clone()) {
                    id.push('+');
                }
                out.push(CountryRule { id, field: f, side, value: v, number });
            }
        }
        Ok(out)
    }

    /// `pack` with the rules of the project's country, less those the pack already has; without
    /// a country the pack itself.
    pub fn with_country_rules(&self, mut pack: NormPack) -> Result<NormPack, Error> {
        for r in self.country_rules()? {
            let Some(p) = pack_rule(&r) else { continue };
            if already(&pack, &p) || pack.rule(&p.id).is_some() {
                continue;
            }
            if pack.source(&p.source).is_none() {
                let s = r.value.source.as_ref();
                pack.sources.push(crate::checks::norm_pack::Source {
                    id: p.source.clone(),
                    title: s.map_or_else(|| "Project's own value".into(), |s| s.title.clone()),
                    licence: s.map_or_else(|| "own".into(), |s| s.licence.clone()),
                    publisher: None,
                    url: s.and_then(|s| s.url.clone()),
                    edition: s.map(|s| s.edition.clone()),
                    verified: s.map(|s| s.read_on.clone()),
                    pack: p.pack.clone(),
                });
            }
            pack.rules.push(p);
        }
        Ok(pack)
    }
}
