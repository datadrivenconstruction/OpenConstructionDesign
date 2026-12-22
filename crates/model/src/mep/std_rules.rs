// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Routing numbers by country (`data/mep_std.json`) and the services country of a project: a
//! setting of its own, stored when the project is created and whenever its country is chosen.
//! Without one, or for a country with no profile, the international base judges, never another
//! country's numbers. Only a verified number is a claim; the rest is advice. A value of a paid
//! standard is not shipped (`ask`): the number entered in the project stands in for it.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use ddc_geom::mep::SystemKind;
use rusqlite::types::Value;
use rusqlite::Connection;

use super::RunSpec;
use crate::country_profile::Val;
use crate::ops::Inv;
use crate::{Error, Model};

pub const DRAIN_SLOPE: &str = "drain.slope_min";
pub const DRAIN_TURN: &str = "drain.turn_max_deg";
pub const WATER_SPEED: &str = "water.speed_max";
pub const WALL_AXIS: &str = "pipe.wall_axis_mm";
pub const INS_WARM: &str = "pipe.insulation_warm";
pub const INS_COLD: &str = "pipe.insulation_cold";
/// The international base.
pub const BASE: &str = "eu";
const KIND: &str = "mep_std";
const KEY: &str = "country";

/// One number (a table by size) with its source.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct StdRule {
    pub key: String,
    /// (largest size, value); size 0 is every larger one.
    pub table: Vec<(f64, f64)>,
    pub standard: String,
    pub clause: String,
    pub url: String,
    pub verified: bool,
    /// Day the source was read.
    pub read: Option<String>,
    /// What the size is: `dn`, or `inner` (inner diameter, mm).
    pub by: String,
    pub note: String,
    /// Only a paid standard gives the value: the table is empty, the project holds the number.
    #[serde(default)]
    pub ask: bool,
}

impl StdRule {
    pub fn cite(&self) -> String {
        if self.clause.is_empty() {
            self.standard.clone()
        } else {
            format!("{}, {}", self.standard, self.clause)
        }
    }
    /// The value for a size; `None` above the last row.
    pub fn at(&self, size: f64) -> Option<f64> {
        self.table
            .iter()
            .find(|r| r.0 == 0.0 || size <= r.0 + 1e-6)
            .map(|r| r.1)
    }
    /// The value for a run, by the size the table uses. Insulation of 0 in the table means as
    /// thick as the inner diameter.
    pub fn of_run(&self, s: &RunSpec) -> Option<f64> {
        let inner = s.section.inner().wh().0 * 1000.0;
        if self.by == "inner" {
            return self.at(inner).map(|v| if v == 0.0 { inner } else { v });
        }
        self.at(s.dn.map_or(inner, f64::from))
    }
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct StdProfile {
    pub country: String,
    pub name: String,
    pub parent: Option<String>,
    pub rules: Vec<StdRule>,
}

#[derive(serde::Deserialize)]
struct File {
    profiles: BTreeMap<String, StdProfile>,
}

fn all() -> &'static BTreeMap<String, StdProfile> {
    static T: OnceLock<File> = OnceLock::new();
    &T.get_or_init(|| {
        serde_json::from_str(include_str!("../../data/mep_std.json")).expect("mep_std.json")
    })
    .profiles
}

/// Every profile by id.
pub fn mep_std_profiles() -> &'static BTreeMap<String, StdProfile> {
    all()
}

/// The profile that judges a project.
#[derive(Clone, Debug, PartialEq)]
pub struct MepProfile {
    pub id: String,
    /// A country of its own; `false` is the international base, which claims nothing.
    pub national: bool,
    /// The country asked for; differs from `id` when it has no profile. Empty: none chosen.
    pub asked: String,
    /// The numbers entered in the project; they come before the shipped ones.
    own: Vec<StdRule>,
}

/// The keys a project may set itself, of `country_profile::Topic::Standards`.
const OWN_KEYS: [&str; 3] = [DRAIN_SLOPE, DRAIN_TURN, WATER_SPEED];

impl MepProfile {
    /// The profile of a country id ("de-by" is "de").
    pub fn named(asked: &str) -> MepProfile {
        let head = asked.split('-').next().unwrap_or("").to_lowercase();
        let national = head != BASE && all().contains_key(&head);
        MepProfile {
            id: if national { head } else { BASE.to_string() },
            national,
            asked: asked.to_string(),
            own: vec![],
        }
    }
    /// The profile with one number of the project, for every size.
    pub fn with_value(mut self, key: &str, value: f64) -> MepProfile {
        let from = self.shipped(key).filter(|r| r.ask);
        let own = StdRule {
            key: key.to_string(),
            table: vec![(0.0, value)],
            standard: from.map_or("value entered in this project".into(), |r| r.standard.clone()),
            clause: from.map_or(String::new(), |r| r.clause.clone()),
            url: String::new(),
            verified: true,
            read: None,
            by: "dn".into(),
            note: "entered in this project".into(),
            ask: false,
        };
        self.own.retain(|r| r.key != key);
        self.own.push(own);
        self
    }
    fn shipped(&self, key: &str) -> Option<&'static StdRule> {
        let mut cur = all().get(&self.id);
        while let Some(p) = cur {
            if let Some(r) = p.rules.iter().find(|r| r.key == key) {
                return Some(r);
            }
            cur = p.parent.as_ref().and_then(|x| all().get(x));
        }
        None
    }
    fn own(&self, key: &str) -> Option<&StdRule> {
        self.own.iter().find(|r| r.key == key)
    }
    /// The number of the project, else the rule of the profile, else of its parent.
    pub fn rule(&self, key: &str) -> Option<&StdRule> {
        self.own(key).or_else(|| self.shipped(key))
    }
    /// The rule when it may be enforced: a number of the project, or a verified one of a chosen
    /// country.
    pub fn claim(&self, key: &str) -> Option<&StdRule> {
        self.own(key).or_else(|| self.enforced(key))
    }
    fn enforced(&self, key: &str) -> Option<&'static StdRule> {
        self.shipped(key).filter(|r| r.verified && self.national)
    }
    /// The rules of the chosen country for this kind of system whose number the project still
    /// has to hold.
    pub fn missing(&self, kind: SystemKind) -> Vec<&StdRule> {
        match self.national {
            true => self.brief(kind).into_iter().filter(|r| r.ask).collect(),
            false => vec![],
        }
    }
    /// The fall a drain is laid with: `pct`, or the verified least one when that is steeper.
    pub fn drain_fall(&self, kind: SystemKind, s: &RunSpec, pct: f64) -> f64 {
        let least = self
            .claim(DRAIN_SLOPE)
            .filter(|_| kind == SystemKind::Sanitary);
        least.and_then(|r| r.of_run(s)).map_or(pct, |m| pct.max(m))
    }
    /// The insulation rule of a kind of system.
    pub fn insulation(&self, kind: SystemKind) -> Option<&'static StdRule> {
        match kind {
            SystemKind::Heating | SystemKind::HotWater => self.enforced(INS_WARM),
            SystemKind::ChilledWater => self.enforced(INS_COLD),
            _ => None,
        }
    }
    /// The few rules a route of this kind needs, verified and not.
    pub fn brief(&self, kind: SystemKind) -> Vec<&StdRule> {
        let keys: &[&str] = match kind {
            SystemKind::Sanitary => &[DRAIN_SLOPE, DRAIN_TURN],
            SystemKind::ColdWater => &[WATER_SPEED],
            SystemKind::HotWater => &[WATER_SPEED, INS_WARM],
            SystemKind::Heating => &[INS_WARM],
            SystemKind::ChilledWater => &[INS_COLD],
            _ => &[],
        };
        keys.iter().filter_map(|k| self.rule(k)).collect()
    }
}

/// The country a new project starts with: the one a language names by itself. Languages of
/// several countries (English, Spanish, Arabic, ...) name one only with a region tag.
pub fn mep_country_for_lang(code: &str) -> Option<&'static str> {
    let c = code.trim().to_lowercase().replace('_', "-");
    let (lang, region) = c.split_once('-').unwrap_or((c.as_str(), ""));
    match (lang, region) {
        ("de", "" | "de") => Some("de"),
        (_, "at") => Some("at"),
        (_, "ch") => Some("ch"),
        ("fr", "" | "fr") => Some("fr"),
        ("ru", "" | "ru") => Some("ru"),
        ("en", "gb" | "uk") => Some("uk"),
        ("en", "us") => Some("us"),
        _ => None,
    }
}

impl Model {
    /// The country whose numbers judge the services of this project. The interface language is
    /// not asked here, so switching it never changes the answer.
    pub fn mep_profile(&self) -> Result<MepProfile, Error> {
        let mut asked = String::new();
        for (key, v, _) in self.props(KIND, 0)? {
            if let (KEY, Value::Text(t)) = (key.as_str(), v) {
                asked = t;
                break;
            }
        }
        let own = self.own_country_values()?;
        Ok(OWN_KEYS.iter().fold(MepProfile::named(&asked), |p, k| match own.get(k) {
            Some(Val::Num(v)) => p.with_value(k, *v),
            _ => p,
        }))
    }

    /// Stores the default country in one undo step (empty: none, the base).
    pub fn set_mep_country(&mut self, id: &str) -> Result<(), Error> {
        if !id.is_empty() && !all().contains_key(id) {
            return Err(Error::Invalid(format!("no services profile {id:?}")));
        }
        let id = id.to_string();
        self.op("mep_country", |db| Ok(((), 0, write_country(db, &id)?)))
    }
}

/// Writes the services country inside an operation.
pub(crate) fn write_country(db: &Connection, id: &str) -> Result<Inv, Error> {
    let inv = crate::imported::prop_restore(db, KIND, 0, KEY)?;
    db.execute(
        "DELETE FROM prop WHERE kind=?1 AND ref=0 AND key=?2",
        rusqlite::params![KIND, KEY],
    )?;
    if !id.is_empty() {
        db.execute(
            "INSERT INTO prop(kind,ref,key,value,unit) VALUES (?1,0,?2,?3,'')",
            rusqlite::params![KIND, KEY, id],
        )?;
    }
    Ok(inv)
}

#[cfg(test)]
#[path = "std_rules_tests.rs"]
mod tests;
