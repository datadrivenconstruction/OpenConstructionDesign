// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Design values of heating, ventilation and cooling. A value is looked up in the project, then
//! in the state, the country, the region and the international default (`data/hvac/*.json` and
//! the norm packs). Only numbers whose source may be reused are in the program; where the
//! country has a rule that may not, the field stays empty and asks. Project values are rows of
//! `prop` (`hvac_profile`, ref 0), so old files open unchanged.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use rusqlite::types::Value;
use rusqlite::Connection;
use serde::Deserialize;

use crate::checks::norm_pack::{NormPack, PackSet};
use crate::ops::Inv;
use crate::{Error, Model};

const KIND: &str = "hvac_profile";
const COUNTRY: &str = "country";
/// Key prefix of the weather station a project value was taken from.
const FROM: &str = "from:";
/// The last layer.
pub const DEFAULT: &str = "generic";

/// Round duct sizes offered, mm: the Renard R10 series of numbers, our own calculation.
pub const ROUND_DUCTS_MM: [u32; 14] =
    [63, 80, 100, 125, 160, 200, 250, 315, 400, 500, 630, 800, 1000, 1250];

/// A design value: key, unit it is stored in, and the range a project value may have.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub key: &'static str,
    pub unit: &'static str,
    pub min: f64,
    pub max: f64,
}

const fn f(key: &'static str, unit: &'static str, min: f64, max: f64) -> Field {
    Field { key, unit, min, max }
}

pub static FIELDS: [Field; 15] = [
    f("outdoor.heating_temp", "degC", -70.0, 40.0),
    f("outdoor.cooling_temp", "degC", 0.0, 60.0),
    f("indoor.heating_temp", "degC", 0.0, 40.0),
    f("indoor.cooling_temp", "degC", 10.0, 40.0),
    f("vent.per_person", "m3/h", 0.0, 1000.0),
    f("vent.per_area", "m3/(h.m2)", 0.0, 500.0),
    f("velocity.duct", "m/s", 0.0, 40.0),
    f("velocity.pipe", "m/s", 0.0, 10.0),
    f("velocity.room", "m/s", 0.0, 5.0),
    f("noise.room", "dB(A)", 0.0, 120.0),
    f("hot_water.store", "degC", 0.0, 100.0),
    f("hot_water.network", "degC", 0.0, 100.0),
    f("hot_water.tap_max", "degC", 0.0, 100.0),
    f("refrigerant.gwp_max", "GWP", 0.0, 20000.0),
    f("refrigerant.charge_max", "kg", 0.0, 10000.0),
];

pub fn field(key: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|x| x.key == key)
}

/// Key of a field in the norm packs.
fn pack_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "outdoor.heating_temp" => "climate.heating_design_temp",
        "outdoor.cooling_temp" => "climate.cooling_design_temp",
        "vent.per_person" => "ventilation.oa_per_person",
        "vent.per_area" => "ventilation.oa_per_area",
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct HvacSource {
    pub title: String,
    pub edition: String,
    pub url: Option<String>,
    pub licence: String,
    /// The line the licence asks for; empty when there is none.
    pub attribution: String,
    pub read_on: String,
}

/// One number of a country file. `applies` and `note` are keys of texts.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Entry {
    key: String,
    applies: String,
    value: f64,
    #[serde(default)]
    to: Option<f64>,
    unit: String,
    source: String,
    #[serde(default)]
    bound: Option<String>,
    #[serde(default)]
    clause: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Ask {
    key: String,
    source: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Profile {
    id: String,
    parent: String,
    level: String,
    sources: BTreeMap<String, HvacSource>,
    values: Vec<Entry>,
    /// Fields the country has a rule for that may not be in the program.
    ask: Vec<Ask>,
    /// Sources to look at for fields nothing is known about.
    links: Vec<String>,
}

/// Design temperatures computed from open weather data.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub country: String,
    pub heating: f64,
    pub cooling: f64,
    pub hours: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Weather {
    source: HvacSource,
    stations: Vec<Station>,
}

macro_rules! profiles {
    ($($p:literal),* $(,)?) => {
        &[$(($p, include_str!(concat!("../data/hvac/", $p, ".json")))),*]
    };
}

const EMBEDDED: &[(&str, &str)] = profiles![
    "ae", "ar", "at", "au", "be", "br", "ca", "ch", "cz", "de", "dk", "es", "eu", "fi", "fr",
    "ie", "in", "it", "jp", "kr", "mx", "nl", "no", "nz", "pl", "pt", "sa", "se", "sg", "tr",
    "tw", "uk", "us", "us-ca", "us-wa", "uy", "za",
];

fn profiles() -> &'static BTreeMap<&'static str, Profile> {
    static P: OnceLock<BTreeMap<&'static str, Profile>> = OnceLock::new();
    P.get_or_init(|| {
        EMBEDDED
            .iter()
            .map(|(id, text)| (*id, serde_json::from_str(text).expect("a shipped HVAC file")))
            .collect()
    })
}

fn weather() -> &'static Weather {
    static W: OnceLock<Weather> = OnceLock::new();
    W.get_or_init(|| {
        serde_json::from_str(include_str!("../data/hvac/weather.json")).expect("shipped weather")
    })
}

pub(crate) fn packs() -> &'static PackSet {
    static S: OnceLock<PackSet> = OnceLock::new();
    S.get_or_init(PackSet::embedded)
}

/// A shipped pack, resolved once; there are few and they never change.
pub(crate) fn pack(id: &str) -> Option<&'static NormPack> {
    static R: Mutex<BTreeMap<String, &'static NormPack>> = Mutex::new(BTreeMap::new());
    let mut r = R.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = r.get(id) {
        return Some(p);
    }
    let p: &'static NormPack = Box::leak(Box::new(packs().resolve(id).ok()?));
    r.insert(id.into(), p);
    Some(p)
}

/// Countries and states a project can choose, by code; regions are layers only.
pub fn countries() -> Vec<&'static str> {
    profiles().values().filter(|p| p.level != "region").map(|p| p.id.as_str()).collect()
}

/// Weather stations of the country, the state's country or one of its parents.
pub fn stations(country: &str) -> Vec<&'static Station> {
    let layers = chain(country);
    weather().stations.iter().filter(|s| layers.contains(&s.country)).collect()
}

/// Layers from the most special to the default.
pub(crate) fn chain(id: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut cur = id.to_string();
    while !out.contains(&cur) {
        let parent = match profiles().get(cur.as_str()) {
            Some(p) => p.parent.clone(),
            None => pack_parent(&cur),
        };
        out.push(cur);
        if parent.is_empty() {
            break;
        }
        cur = parent;
    }
    if out.last().is_none_or(|l| l != DEFAULT) {
        out.push(DEFAULT.into());
    }
    out
}

fn pack_parent(id: &str) -> String {
    let Some(p) = pack(id) else { return String::new() };
    p.chain.iter().rev().nth(1).cloned().unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Project,
    State,
    Country,
    Region,
    Default,
}

fn layer(id: &str) -> Layer {
    match profiles().get(id).map(|p| p.level.as_str()) {
        Some("subdivision") => Layer::State,
        Some("region") => Layer::Region,
        None if id == DEFAULT => Layer::Default,
        None if id.contains('-') => Layer::State,
        _ => Layer::Country,
    }
}

/// How far a number was checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Read on the page of its source.
    Read,
    NotVerified,
    /// Computed from open weather data; not the legal value.
    Computed,
    /// Typed by the user.
    User,
}

/// One number with where it comes from. `to` closes a range.
#[derive(Clone, Debug, PartialEq)]
pub struct HvacValue {
    pub value: f64,
    pub to: Option<f64>,
    pub unit: &'static str,
    /// `>=`, `<=`, `>`, `<` or empty.
    pub bound: String,
    /// Key of what the number is for; empty for all.
    pub applies: String,
    /// Key of a remark; empty for none.
    pub note: String,
    pub layer: Layer,
    /// Id of the country, state or region, or the name of the station; empty for a typed value.
    pub origin: String,
    pub status: Status,
    pub source: Option<HvacSource>,
    pub clause: String,
    /// Day the rule came into force, when it was read.
    pub valid_from: Option<String>,
}

/// What the program knows about a field.
#[derive(Clone, Debug, PartialEq)]
pub struct HvacField {
    pub field: &'static Field,
    /// The value in use is the first; empty: the user has to type one.
    pub values: Vec<HvacValue>,
    /// Pages to look at while the field is empty.
    pub links: Vec<HvacSource>,
    /// The country has a rule for this field that may not be in the program.
    pub rule_not_shipped: bool,
}

/// A number from a pack may be shown as a country value only when its licence allows reuse.
fn pack_licence_ok(l: &str) -> bool {
    matches!(l, "own" | "ogl" | "open")
}

fn file_values(p: &Profile, f: &'static Field) -> Vec<HvacValue> {
    p.values
        .iter()
        .filter(|e| e.key == f.key && e.unit == f.unit)
        .map(|e| HvacValue {
            value: e.value,
            to: e.to,
            unit: f.unit,
            bound: e.bound.clone().unwrap_or_default(),
            applies: e.applies.clone(),
            note: e.note.clone().unwrap_or_default(),
            layer: layer(&p.id),
            origin: p.id.clone(),
            status: Status::Read,
            source: p.sources.get(&e.source).cloned(),
            clause: e.clause.clone().unwrap_or_default(),
            valid_from: e.from.clone(),
        })
        .collect()
}

enum Pack {
    None,
    Closed(HvacSource),
    Value(Box<HvacValue>),
}

/// The number a pack itself states (not one it inherits).
fn pack_value(id: &str, f: &'static Field) -> Pack {
    let Some(key) = pack_key(f.key) else { return Pack::None };
    let Some(p) = pack(id) else { return Pack::None };
    let Some(d) = p.dim(key).filter(|d| d.pack == id) else { return Pack::None };
    let Some(v) = d.value.as_f64() else { return Pack::None };
    let src = p.source(&d.source);
    let licence = src.map_or("", |s| s.licence.as_str());
    let source = HvacSource {
        title: src.map_or_else(|| d.source.clone(), |s| s.title.clone()),
        edition: src.and_then(|s| s.edition.clone()).unwrap_or_default(),
        url: src.and_then(|s| s.url.clone()),
        licence: licence.into(),
        attribution: String::new(),
        read_on: src.and_then(|s| s.verified.clone()).unwrap_or_default(),
    };
    if !pack_licence_ok(licence) {
        return Pack::Closed(source);
    }
    Pack::Value(Box::new(HvacValue {
        value: v,
        to: None,
        unit: f.unit,
        bound: String::new(),
        applies: String::new(),
        note: String::new(),
        layer: layer(id),
        origin: id.into(),
        status: if d.verified { Status::Read } else { Status::NotVerified },
        source: Some(source),
        clause: d.clause.strip_prefix("dims, ").unwrap_or(&d.clause).to_string(),
        valid_from: None,
    }))
}

/// The field without the project's own value.
pub fn shipped(country: &str, f: &'static Field) -> HvacField {
    let mut out = HvacField { field: f, values: vec![], links: vec![], rule_not_shipped: false };
    for id in chain(country) {
        if let Some(p) = profiles().get(id.as_str()) {
            out.values = file_values(p, f);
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
        match pack_value(&id, f) {
            Pack::Value(v) => {
                out.values = vec![*v];
                return out;
            }
            Pack::Closed(s) => {
                out.links.insert(0, s);
                out.rule_not_shipped = true;
                return out;
            }
            Pack::None => {}
        }
    }
    out
}

fn put(db: &Connection, key: &str, v: Option<(Value, &str)>) -> Result<Inv, Error> {
    let inv = crate::imported::prop_restore(db, KIND, 0, key)?;
    db.execute(
        "DELETE FROM prop WHERE kind=?1 AND ref=0 AND key=?2",
        rusqlite::params![KIND, key],
    )?;
    if let Some((v, unit)) = v {
        db.execute(
            "INSERT INTO prop(kind,ref,key,value,unit) VALUES (?1,0,?2,?3,?4)",
            rusqlite::params![KIND, key, v, unit],
        )?;
    }
    Ok(inv)
}

fn checked(key: &str, v: f64) -> Result<&'static Field, Error> {
    let f = field(key).ok_or_else(|| Error::Invalid(format!("no HVAC value {key:?}")))?;
    if !v.is_finite() || v < f.min || v > f.max {
        return Err(Error::Invalid(format!("{key}: {} to {} {}", f.min, f.max, f.unit)));
    }
    Ok(f)
}

impl Model {
    /// The country of the design values: the one chosen for them, else the project's, else that
    /// of its norm pack, else the default. The interface language is not asked, so it never
    /// changes a number.
    pub fn hvac_country(&self) -> Result<String, Error> {
        for (key, v, _) in self.props(KIND, 0)? {
            if let (COUNTRY, Value::Text(t)) = (key.as_str(), v) {
                if profiles().get(t.as_str()).is_some_and(|p| p.level != "region") {
                    return Ok(t);
                }
            }
        }
        let chosen = self.project_country()?;
        if profiles().contains_key(chosen.as_str()) {
            return Ok(chosen);
        }
        let pack = self.norm_locale()?.pack;
        Ok(if packs().has(&pack) { pack } else { DEFAULT.into() })
    }

    /// The country chosen for the design values; empty: the one of the norm pack.
    pub fn hvac_country_choice(&self) -> Result<String, Error> {
        let mut out = String::new();
        for (key, v, _) in self.props(KIND, 0)? {
            if let (COUNTRY, Value::Text(t)) = (key.as_str(), v) {
                out = t;
            }
        }
        Ok(out)
    }

    /// Chooses the country in one undo step (empty: that of the norm pack).
    pub fn set_hvac_country(&mut self, id: &str) -> Result<bool, Error> {
        if !id.is_empty() && !countries().contains(&id) {
            return Err(Error::Invalid(format!("no HVAC country {id:?}")));
        }
        if id == self.hvac_country_choice()? {
            return Ok(false);
        }
        let id = id.to_string();
        self.op("hvac_country", |db| {
            let v = (!id.is_empty()).then(|| (Value::Text(id.clone()), ""));
            Ok((true, 0, put(db, COUNTRY, v)?))
        })
    }

    /// The project's own value of a field and the station it came from. A stored value that is
    /// no number or out of range is not used.
    fn hvac_project_value(&self, f: &'static Field) -> Result<Option<HvacValue>, Error> {
        let (mut num, mut from) = (None, String::new());
        for (key, v, unit) in self.props(KIND, 0)? {
            match v {
                Value::Real(x) if key == f.key && unit == f.unit => num = Some(x),
                Value::Integer(x) if key == f.key && unit == f.unit => num = Some(x as f64),
                Value::Text(t) if key.strip_prefix(FROM) == Some(f.key) => from = t,
                _ => {}
            }
        }
        let Some(v) = num.filter(|v| checked(f.key, *v).is_ok()) else { return Ok(None) };
        let st = weather().stations.iter().find(|s| s.id == from);
        Ok(Some(HvacValue {
            value: v,
            to: None,
            unit: f.unit,
            bound: String::new(),
            applies: String::new(),
            note: String::new(),
            layer: Layer::Project,
            origin: st.map_or_else(String::new, |s| s.name.clone()),
            status: if st.is_some() { Status::Computed } else { Status::User },
            source: st.map(|_| weather().source.clone()),
            clause: String::new(),
            valid_from: None,
        }))
    }

    /// A field with the project's value first, then the country's.
    pub fn hvac_field(&self, key: &str) -> Result<HvacField, Error> {
        let f = field(key).ok_or_else(|| Error::Invalid(format!("no HVAC value {key:?}")))?;
        let mut out = shipped(&self.hvac_country()?, f);
        if let Some(v) = self.hvac_project_value(f)? {
            out.values.insert(0, v);
        }
        Ok(out)
    }

    /// The number to calculate with; `None`: there is none, so the user must be asked.
    pub fn hvac_value(&self, key: &str) -> Result<Option<HvacValue>, Error> {
        Ok(self.hvac_field(key)?.values.into_iter().next())
    }

    /// Stores (`Some`) or clears the project's own value in one undo step; `false` when nothing
    /// differs. The unit is the field's.
    pub fn set_hvac_value(&mut self, key: &str, v: Option<f64>) -> Result<bool, Error> {
        let f = field(key).ok_or_else(|| Error::Invalid(format!("no HVAC value {key:?}")))?;
        if let Some(v) = v {
            checked(key, v)?;
        }
        let old = self.hvac_project_value(f)?;
        let same = match (&old, v) {
            (Some(o), Some(v)) => o.value == v && o.status == Status::User,
            (None, None) => true,
            _ => false,
        };
        if same {
            return Ok(false);
        }
        self.op("hvac_value", |db| {
            let inv = put(db, f.key, v.map(|v| (Value::Real(v), f.unit)))?;
            Ok((true, 0, put(db, &format!("{FROM}{}", f.key), None)?.then(inv)))
        })
    }

    /// Takes both outdoor temperatures of a weather station, or clears them (empty id), in one
    /// undo step.
    pub fn set_hvac_station(&mut self, id: &str) -> Result<(), Error> {
        if id.is_empty() {
            return self.op("hvac_station", |db| {
                let mut inv = Inv::default();
                for key in ["outdoor.heating_temp", "outdoor.cooling_temp"] {
                    inv = put(db, key, None)?.then(inv);
                    inv = put(db, &format!("{FROM}{key}"), None)?.then(inv);
                }
                Ok(((), 0, inv))
            });
        }
        let st = weather()
            .stations
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| Error::Invalid(format!("no weather station {id:?}")))?;
        let rows = [("outdoor.heating_temp", st.heating), ("outdoor.cooling_temp", st.cooling)];
        self.op("hvac_station", |db| {
            let mut inv = Inv::default();
            for (key, v) in rows {
                let f = checked(key, v)?;
                inv = put(db, key, Some((Value::Real(v), f.unit)))?.then(inv);
                let from = Some((Value::Text(st.id.clone()), ""));
                inv = put(db, &format!("{FROM}{key}"), from)?.then(inv);
            }
            Ok(((), 0, inv))
        })
    }
}

#[cfg(test)]
#[path = "hvac_profile_tests.rs"]
mod tests;
