// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The one country of a project and the rules that follow it: structures, building design and
//! drawings (`data/country/<topic>/<id>.json`). A value is looked up in the project, then in the
//! state, the country and the region. Only numbers read in a source that may be reused are in the
//! program. The choice and the project's own values are rows of `prop` (`country_profile`, ref 0);
//! without a choice nothing is written or read.

mod building;
mod drawing;
pub mod rules;
mod structure;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use rusqlite::types::Value;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::Value as J;

pub use crate::hvac_profile::Layer;
use crate::ops::Inv;
use crate::{hvac_profile as hvac, Error, Model};

const KIND: &str = "country_profile";
const COUNTRY: &str = "country";
/// Prefix of what a follower held before the country was chosen.
const BEFORE: &str = "before:";
const NORM: (&str, &str) = ("norm_project", "pack");
const MEP: (&str, &str) = ("mep_std", "country");
const HVAC: (&str, &str) = ("hvac_profile", "country");
const FOLLOWERS: [(&str, &str); 3] = [NORM, MEP, HVAC];
/// Longest word or list a project value may be.
const MAX_TEXT: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Topic {
    Structure,
    Building,
    Drawing,
}

impl Topic {
    pub const ALL: [Topic; 3] = [Topic::Structure, Topic::Building, Topic::Drawing];

    pub fn name(self) -> &'static str {
        match self {
            Topic::Structure => "structure",
            Topic::Building => "building",
            Topic::Drawing => "drawing",
        }
    }
    pub fn fields(self) -> &'static [Field] {
        match self {
            Topic::Structure => structure::FIELDS,
            Topic::Building => building::FIELDS,
            Topic::Drawing => drawing::FIELDS,
        }
    }
    fn files(self) -> &'static [&'static str] {
        match self {
            Topic::Structure => structure::FILES,
            Topic::Building => building::FILES,
            Topic::Drawing => drawing::FILES,
        }
    }
}

/// What a field holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// A number and the range it must lie in.
    Num(f64, f64),
    /// One of these words.
    Word(&'static [&'static str]),
    List,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Min,
    Max,
}

/// What the model is measured by: an expression of one category, or `num / den` of a room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Measure {
    Formula { cat: &'static str, expr: &'static str },
    RoomRatio { num: &'static str, den: &'static str },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub key: &'static str,
    pub unit: &'static str,
    pub shape: Shape,
    /// How the checker tests the model; `None`: the value is only shown.
    pub check: Option<(Measure, Side)>,
}

pub(crate) const fn num(key: &'static str, unit: &'static str, min: f64, max: f64) -> Field {
    Field { key, unit, shape: Shape::Num(min, max), check: None }
}

pub(crate) const fn word(key: &'static str, words: &'static [&'static str]) -> Field {
    Field { key, unit: "", shape: Shape::Word(words), check: None }
}

pub(crate) const fn list(key: &'static str, unit: &'static str) -> Field {
    Field { key, unit, shape: Shape::List, check: None }
}

impl Field {
    pub(crate) const fn check(mut self, cat: &'static str, expr: &'static str, side: Side) -> Field {
        self.check = Some((Measure::Formula { cat, expr }, side));
        self
    }
    pub(crate) const fn ratio(mut self, num: &'static str, den: &'static str, side: Side) -> Field {
        self.check = Some((Measure::RoomRatio { num, den }, side));
        self
    }
    pub fn topic(&self) -> Topic {
        let has = |t: &Topic| t.fields().iter().any(|f| f.key == self.key);
        Topic::ALL.into_iter().find(has).unwrap_or(Topic::Building)
    }
}

/// A field of any topic.
pub fn field(key: &str) -> Option<&'static Field> {
    Topic::ALL.into_iter().flat_map(Topic::fields).find(|f| f.key == key)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Num(f64),
    Word(String),
    List(Vec<String>),
}

impl Val {
    pub fn as_num(&self) -> Option<f64> {
        match self {
            Val::Num(x) => Some(*x),
            _ => None,
        }
    }
    pub fn as_word(&self) -> Option<&str> {
        match self {
            Val::Word(w) => Some(w),
            _ => None,
        }
    }
    pub fn items(&self) -> &[String] {
        match self {
            Val::List(v) => v,
            _ => &[],
        }
    }
    pub fn json(&self) -> J {
        match self {
            Val::Num(x) => J::from(*x),
            Val::Word(w) => J::from(w.as_str()),
            Val::List(v) => J::from(v.clone()),
        }
    }
}

/// Why `v` may not stand in the field; `None`: it may.
fn problem(f: &Field, v: &Val) -> Option<String> {
    let short = |s: &String| !s.trim().is_empty() && s.chars().count() <= MAX_TEXT && !s.chars().any(char::is_control);
    match (f.shape, v) {
        (Shape::Num(lo, hi), Val::Num(x)) if x.is_finite() && (lo..=hi).contains(x) => None,
        (Shape::Num(lo, hi), _) => Some(format!("{}: {lo} to {hi} {}", f.key, f.unit)),
        (Shape::Word(ws), Val::Word(w)) if ws.contains(&w.as_str()) => None,
        (Shape::Word(ws), _) => Some(format!("{}: one of {}", f.key, ws.join(", "))),
        (Shape::List, Val::List(l)) if !l.is_empty() && l.len() <= 64 && l.iter().all(short) => None,
        (Shape::List, _) => Some(format!("{}: a list of short words or numbers", f.key)),
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub title: String,
    pub edition: String,
    pub url: Option<String>,
    pub licence: String,
    pub attribution: String,
    pub read_on: String,
    /// `yes`, `lawyer_check` or `no`.
    pub may_ship: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
enum Item {
    Num(f64),
    Text(String),
}

/// The number as the source prints it, when the unit was converted.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Orig {
    pub value: f64,
    pub unit: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    key: String,
    #[serde(default)]
    applies: String,
    #[serde(default)]
    zone: String,
    #[serde(default)]
    typology: Vec<String>,
    #[serde(default)]
    room_kind: Vec<String>,
    #[serde(default)]
    value: Option<f64>,
    #[serde(default)]
    word: Option<String>,
    #[serde(default)]
    list: Option<Vec<Item>>,
    #[serde(default)]
    to: Option<f64>,
    #[serde(default)]
    orig: Option<Orig>,
    unit: String,
    #[serde(default)]
    bound: String,
    source: String,
    clause: String,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    note: String,
}

impl Entry {
    /// The one value of the entry; `None` when it has none or several.
    fn val(&self) -> Option<Val> {
        match (self.value, &self.word, &self.list) {
            (Some(x), None, None) => Some(Val::Num(x)),
            (None, Some(w), None) => Some(Val::Word(w.clone())),
            (None, None, Some(l)) => Some(Val::List(
                l.iter()
                    .map(|i| match i {
                        Item::Num(x) => x.to_string(),
                        Item::Text(t) => t.clone(),
                    })
                    .collect(),
            )),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    key: String,
    source: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    id: String,
    parent: String,
    level: String,
    sources: BTreeMap<String, Source>,
    values: Vec<Entry>,
    ask: Vec<Ask>,
    links: Vec<String>,
}

type Profiles = BTreeMap<String, Profile>;

fn profiles(t: Topic) -> &'static Profiles {
    static P: OnceLock<[Profiles; 3]> = OnceLock::new();
    let all = P.get_or_init(|| {
        Topic::ALL.map(|t| {
            t.files()
                .iter()
                .map(|text| serde_json::from_str::<Profile>(text).expect("a shipped country file"))
                .map(|p| (p.id.clone(), p))
                .collect()
        })
    });
    &all[t as usize]
}

/// How far a value was checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Read on the page of its source.
    Read,
    /// Typed by the user.
    User,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CountryValue {
    pub value: Val,
    pub to: Option<f64>,
    pub orig: Option<Orig>,
    pub bound: String,
    pub applies: String,
    pub zone: String,
    pub typology: Vec<String>,
    pub room_kind: Vec<String>,
    pub note: String,
    pub layer: Layer,
    /// Id of the country, state or region; empty for the project's own value.
    pub origin: String,
    pub status: Status,
    pub source: Option<Source>,
    pub clause: String,
    pub valid_from: Option<String>,
}

/// What the program knows about a field.
#[derive(Clone, Debug, PartialEq)]
pub struct CountryField {
    pub field: &'static Field,
    /// The values in use; the project's own one stands first. Empty: there is none.
    pub values: Vec<CountryValue>,
    pub links: Vec<Source>,
    /// The country has a rule that may not be in the program.
    pub rule_not_shipped: bool,
}

impl CountryField {
    /// The value in use when it needs no condition: the project's own, else the first that
    /// applies always.
    pub fn plain(&self) -> Option<&CountryValue> {
        let always = |v: &&CountryValue| {
            v.layer == Layer::Project
                || (v.applies.is_empty() && v.zone.is_empty() && v.typology.is_empty() && v.room_kind.is_empty())
        };
        self.values.iter().find(always)
    }
}

fn layer(level: &str) -> Layer {
    match level {
        "subdivision" => Layer::State,
        "region" => Layer::Region,
        _ => Layer::Country,
    }
}

/// The field without the project's own value; no country, no value.
pub fn shipped(country: &str, f: &'static Field) -> CountryField {
    let mut out = CountryField { field: f, values: vec![], links: vec![], rule_not_shipped: false };
    if country.is_empty() {
        return out;
    }
    let files = profiles(f.topic());
    for id in hvac::chain(country) {
        let Some(p) = files.get(&id) else { continue };
        for e in p.values.iter().filter(|e| e.key == f.key && e.unit == f.unit) {
            let Some(value) = e.val() else { continue };
            out.values.push(CountryValue {
                value,
                to: e.to,
                orig: e.orig.clone(),
                bound: e.bound.clone(),
                applies: e.applies.clone(),
                zone: e.zone.clone(),
                typology: e.typology.clone(),
                room_kind: e.room_kind.clone(),
                note: e.note.clone(),
                layer: layer(&p.level),
                origin: p.id.clone(),
                status: Status::Read,
                source: p.sources.get(&e.source).cloned(),
                clause: e.clause.clone(),
                valid_from: e.from.clone(),
            });
        }
        if !out.values.is_empty() {
            return out;
        }
        if let Some(a) = p.ask.iter().find(|a| a.key == f.key) {
            out.links.extend(p.sources.get(&a.source).cloned());
            out.rule_not_shipped = true;
            return out;
        }
        out.links.extend(p.links.iter().filter_map(|l| p.sources.get(l).cloned()));
    }
    out
}

/// Countries and states a project can choose, by code: those the program has any rules for.
pub fn countries() -> Vec<String> {
    let mut out: Vec<String> = hvac::countries().into_iter().map(String::from).collect();
    out.extend(hvac::packs().ids().into_iter().filter(|id| !matches!(*id, "eu" | "generic")).map(String::from));
    out.sort();
    out.dedup();
    out
}

/// The norm pack that judges a country: its own, else that of its nearest layer.
pub(crate) fn pack_of(country: &str) -> String {
    let set = hvac::packs();
    hvac::chain(country).into_iter().find(|id| set.has(id)).unwrap_or_else(|| hvac::DEFAULT.into())
}

fn put(db: &Connection, (kind, key): (&str, &str), v: Option<(Value, &str)>) -> Result<Inv, Error> {
    let inv = crate::imported::prop_restore(db, kind, 0, key)?;
    db.execute("DELETE FROM prop WHERE kind=?1 AND ref=0 AND key=?2", rusqlite::params![kind, key])?;
    if let Some((v, unit)) = v {
        db.execute(
            "INSERT INTO prop(kind,ref,key,value,unit) VALUES (?1,0,?2,?3,?4)",
            rusqlite::params![kind, key, v, unit],
        )?;
    }
    Ok(inv)
}

fn text(s: &str) -> Option<(Value, &'static str)> {
    (!s.is_empty()).then(|| (Value::Text(s.to_string()), ""))
}

impl Model {
    fn prop_text(&self, (kind, key): (&str, &str)) -> Result<Option<String>, Error> {
        Ok(self.props(kind, 0)?.into_iter().find_map(|(k, v, _)| match v {
            Value::Text(t) if k == key => Some(t),
            _ => None,
        }))
    }

    /// The country of the project; empty: none chosen. An id the program does not know is none.
    pub fn project_country(&self) -> Result<String, Error> {
        let id = self.prop_text((KIND, COUNTRY))?.unwrap_or_default();
        Ok(if countries().contains(&id) { id } else { String::new() })
    }

    /// Chooses the country in one undo step: the norm pack, the pipe rules and the heating and
    /// cooling values follow it. Empty puts back what they were before the first choice.
    pub fn set_project_country(&mut self, id: &str) -> Result<bool, Error> {
        if !id.is_empty() && !countries().iter().any(|c| c == id) {
            return Err(Error::Invalid(format!("no country {id:?}")));
        }
        let old = self.prop_text((KIND, COUNTRY))?.unwrap_or_default();
        if id == old {
            return Ok(false);
        }
        let now: Vec<String> = FOLLOWERS
            .iter()
            .map(|f| Ok(self.prop_text(*f)?.unwrap_or_default()))
            .collect::<Result<_, Error>>()?;
        let before: Vec<String> = FOLLOWERS
            .iter()
            .map(|f| Ok(self.prop_text((KIND, &format!("{BEFORE}{}", f.0)))?.unwrap_or_default()))
            .collect::<Result<_, Error>>()?;
        let set_by = |c: &str| [pack_of(c), c.to_string(), String::new()];
        let want: Vec<String> = if id.is_empty() {
            // a follower changed by hand since then is the user's choice and stays
            let ours = set_by(&old);
            (0..3).map(|k| if now[k] == ours[k] { before[k].clone() } else { now[k].clone() }).collect()
        } else {
            set_by(id).to_vec()
        };
        let keep = if id.is_empty() {
            vec![String::new(); 3]
        } else if old.is_empty() {
            now
        } else {
            before
        };
        let id = id.to_string();
        self.op("project_country", |db| {
            let mut inv = put(db, (KIND, COUNTRY), text(&id))?;
            for (k, f) in FOLLOWERS.iter().enumerate() {
                inv = put(db, *f, text(&want[k]))?.then(inv);
                inv = put(db, (KIND, &format!("{BEFORE}{}", f.0)), text(&keep[k]))?.then(inv);
            }
            Ok((true, 0, inv))
        })
    }

    /// The project's own value; a stored one that does not fit the field is not used.
    fn own_country_value(&self, f: &'static Field) -> Result<Option<CountryValue>, Error> {
        let mut found = None;
        for (key, v, unit) in self.props(KIND, 0)? {
            if key != f.key || unit != f.unit {
                continue;
            }
            found = match (f.shape, v) {
                (Shape::Num(..), Value::Real(x)) => Some(Val::Num(x)),
                (Shape::Num(..), Value::Integer(x)) => Some(Val::Num(x as f64)),
                (Shape::Word(_), Value::Text(t)) => Some(Val::Word(t)),
                (Shape::List, Value::Text(t)) => serde_json::from_str(&t).ok().map(Val::List),
                _ => None,
            };
        }
        Ok(found.filter(|v| problem(f, v).is_none()).map(|value| CountryValue {
            value,
            to: None,
            orig: None,
            bound: String::new(),
            applies: String::new(),
            zone: String::new(),
            typology: vec![],
            room_kind: vec![],
            note: String::new(),
            layer: Layer::Project,
            origin: String::new(),
            status: Status::User,
            source: None,
            clause: String::new(),
            valid_from: None,
        }))
    }

    /// A field with the project's own value first, then those of its country.
    pub fn country_field(&self, key: &str) -> Result<CountryField, Error> {
        let f = field(key).ok_or_else(|| Error::Invalid(format!("no country value {key:?}")))?;
        let mut out = shipped(&self.project_country()?, f);
        if let Some(v) = self.own_country_value(f)? {
            out.values.insert(0, v);
        }
        Ok(out)
    }

    /// Stores (`Some`) or clears the project's own value in one undo step; `false` when nothing
    /// differs.
    pub fn set_country_value(&mut self, key: &str, v: Option<Val>) -> Result<bool, Error> {
        let f = field(key).ok_or_else(|| Error::Invalid(format!("no country value {key:?}")))?;
        if let Some(p) = v.as_ref().and_then(|v| problem(f, v)) {
            return Err(Error::Invalid(p));
        }
        if self.own_country_value(f)?.map(|o| o.value) == v {
            return Ok(false);
        }
        let row = match &v {
            None => None,
            Some(Val::Num(x)) => Some(Value::Real(*x)),
            Some(Val::Word(w)) => Some(Value::Text(w.clone())),
            Some(l) => Some(Value::Text(l.json().to_string())),
        };
        self.op("country_value", |db| Ok((true, 0, put(db, (KIND, f.key), row.map(|r| (r, f.unit)))?)))
    }

    /// The word of a drawing field in use, for defaults of sheets. A limit ("at least 1:200") is
    /// no default.
    pub fn country_word(&self, key: &str) -> Result<Option<String>, Error> {
        let f = self.country_field(key)?;
        Ok(f.plain().filter(|v| v.bound.is_empty()).and_then(|v| v.value.as_word().map(String::from)))
    }
}

#[cfg(test)]
#[path = "country_profile_tests.rs"]
mod tests;
