// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! buildingSMART Data Dictionary (bSDD) classes on elements. [`run`] is the one function the
//! dialog and the AI tools call: search by text, assign a class with properties, clear, read.
//!
//! Offline it searches a small bundled subset (`data/bsdd_cache.json`). The optional online
//! lookup is off until a setting turns it on ([`set_online`]) and sends the search text and the
//! dictionary only ([`search_url`]); a failure there leaves the bundled hits and says so.
//!
//! A class sits on the element as `bSDD.<dictionary>.Uri|Code|Name` properties, which the IFC
//! export writes as an IfcClassificationReference with Location = the URI and the import reads
//! back; its property values are ordinary `<Set>.<Name>` properties.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use rusqlite::types::Value;
use serde::Deserialize;

use crate::{Model, PropWrite};

/// Property key prefix of an assigned class.
pub const PREFIX: &str = "bSDD.";
const URI: &str = "Uri";
const CODE: &str = "Code";
const NAME: &str = "Name";
/// Hits one search returns at most.
pub const LIMIT_MAX: usize = 50;
pub const LIMIT_DEFAULT: usize = 20;
/// Longest search text; longer text is cut, never sent whole.
pub const TEXT_MAX: usize = 120;
/// Elements one assignment may reach.
pub const TARGETS_MAX: usize = 100_000;
const API: &str = "https://api.bsdd.buildingsmart.org/api/TextSearch/v2";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Text,
    Bool,
    Number,
}

/// A property a class defines.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PropDef {
    pub set: String,
    pub name: String,
    #[serde(default)]
    pub kind: Kind,
}

impl PropDef {
    pub fn key(&self) -> String {
        format!("{}.{}", self.set, self.name)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Class {
    pub uri: String,
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub synonyms: Vec<String>,
    #[serde(default)]
    pub properties: Vec<PropDef>,
    /// Short name of the dictionary; filled in on load.
    #[serde(skip)]
    pub dictionary: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Dictionary {
    /// Short name, the key in the properties: `IFC`, `Uniclass`.
    pub name: String,
    pub title: String,
    pub publisher: String,
    pub version: String,
    pub uri: String,
    pub classes: Vec<Class>,
}

#[derive(Deserialize)]
struct Cache {
    dictionaries: Vec<Dictionary>,
}

/// The bundled dictionaries.
pub fn dictionaries() -> &'static [Dictionary] {
    static C: OnceLock<Vec<Dictionary>> = OnceLock::new();
    C.get_or_init(|| {
        let mut c: Cache = serde_json::from_str(include_str!("../data/bsdd_cache.json"))
            .expect("bundled bSDD cache is valid");
        for d in &mut c.dictionaries {
            for k in &mut d.classes {
                k.dictionary = d.name.clone();
            }
        }
        c.dictionaries
    })
}

/// Where the classes of an online lookup come from: the public bSDD API in the app, a mock in
/// tests. It gets the search text and the dictionary only.
pub trait Online: Send + Sync {
    fn search(&self, text: &str, dictionary: Option<&str>) -> Result<Vec<Class>, String>;
}

static ONLINE_ON: AtomicBool = AtomicBool::new(false);
static PROVIDER: OnceLock<Box<dyn Online>> = OnceLock::new();
/// Classes an online search returned, so a later assign by URI knows them.
static SEEN: Mutex<Option<HashMap<String, Class>>> = Mutex::new(None);

/// The setting: online lookup on or off (off by default, never remembered here).
pub fn set_online(on: bool) {
    ONLINE_ON.store(on, Ordering::Relaxed);
}
pub fn online_enabled() -> bool {
    ONLINE_ON.load(Ordering::Relaxed)
}
/// Installs the online source once; later calls are ignored.
pub fn set_provider(p: Box<dyn Online>) {
    let _ = PROVIDER.set(p);
}

/// The URL of an online search. It holds the search text and the dictionary and nothing else.
pub fn search_url(text: &str, dictionary_uri: Option<&str>) -> String {
    let mut u = format!("{API}?SearchText={}&TypeFilter=Classes", pct(&clip(text)));
    if let Some(d) = dictionary_uri {
        u += &format!("&DictionaryUris={}", pct(d));
    }
    u
}

fn clip(t: &str) -> String {
    t.trim().chars().take(TEXT_MAX).collect()
}

fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            o.push(b as char);
        } else {
            o += &format!("%{b:02X}");
        }
    }
    o
}

/// Classes of an online reply. The reply names its fields `classUri`/`uri`, `classCode`/`code`,
/// `className`/`name` and `dictionaryName`; a row without a URI or a name is dropped.
pub fn parse_online(json: &str) -> Result<Vec<Class>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("reply is not JSON: {e}"))?;
    let rows = v["classes"].as_array().or_else(|| v.as_array()).ok_or("reply has no classes")?;
    let s = |r: &serde_json::Value, ks: &[&str]| {
        ks.iter().find_map(|k| r[*k].as_str()).map(|t| t.trim().to_string()).unwrap_or_default()
    };
    Ok(rows
        .iter()
        .filter_map(|r| {
            let (uri, name) = (s(r, &["uri", "classUri"]), s(r, &["name", "className"]));
            if !uri.starts_with("https://") || name.is_empty() {
                return None;
            }
            let code = Some(s(r, &["code", "classCode"])).filter(|c| !c.is_empty()).unwrap_or_else(|| name.clone());
            let dictionary = Some(s(r, &["dictionaryName"])).filter(|d| !d.is_empty()).unwrap_or_else(|| dict_of_uri(&uri));
            Some(Class { uri, code, name, synonyms: vec![], properties: vec![], dictionary })
        })
        .collect())
}

/// `https://host/uri/<org>/<dictionary>/<version>/class/<code>` -> `<dictionary>`.
fn dict_of_uri(u: &str) -> String {
    let p: Vec<&str> = u.split('/').collect();
    p.iter().position(|s| *s == "uri").and_then(|i| p.get(i + 2)).map_or_else(String::new, |s| (*s).to_string())
}

/// One thing to do. Targets are `(table, id)`, such as `("wall", 5)`.
#[derive(Clone, Debug)]
pub enum Op {
    Search { text: String, dictionary: Option<String>, limit: usize },
    Assign { targets: Vec<(String, i64)>, uri: String, props: BTreeMap<String, String> },
    /// `dictionary` None clears every class.
    Clear { targets: Vec<(String, i64)>, dictionary: Option<String> },
    Get { target: (String, i64) },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Bundled,
    Online,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub class: Class,
    pub source: Source,
}

/// What the online lookup did for a search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnlineState {
    Off,
    Used,
    Failed(String),
}

/// A class on an element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assigned {
    pub dictionary: String,
    pub uri: String,
    pub code: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub enum Out {
    Found { hits: Vec<Hit>, online: OnlineState },
    Assigned { elements: usize, class: Class, props: usize },
    Cleared { elements: usize },
    Current(Vec<Assigned>),
}

/// A refusal with a code and a hint for the next step. Nothing is changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
    pub hint: String,
    /// The values the worded text of a screen needs, by placeholder name.
    pub args: Vec<(&'static str, String)>,
}

impl Refusal {
    /// The i18n key of the worded text for a screen: `cls.bsdd.err.<code>`, with the kind of
    /// value for a refused property value.
    pub fn key(&self) -> String {
        let kind = self.args.iter().find(|a| a.0 == "kind").map(|a| format!("_{}", a.1));
        format!("cls.bsdd.err.{}{}", self.code, kind.unwrap_or_default())
    }

    fn with(mut self, k: &'static str, v: impl Into<String>) -> Self {
        self.args.push((k, v.into()));
        self
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}. {}", self.message, self.hint)
    }
}

impl std::error::Error for Refusal {}

fn refuse(code: &'static str, message: impl Into<String>, hint: impl Into<String>) -> Refusal {
    Refusal { code, message: message.into(), hint: hint.into(), args: vec![] }
}

/// The one entry point: online lookup as the setting and the installed source give it.
pub fn run(model: &mut Model, op: Op) -> Result<Out, Refusal> {
    let on = online_enabled().then(|| PROVIDER.get().map(|b| b.as_ref())).flatten();
    run_with(model, op, on)
}

/// A search with the online lookup on or off, for a worker thread: it needs no model.
pub fn find(text: &str, dictionary: Option<&str>, limit: usize, online: bool) -> Result<Out, Refusal> {
    let on = online.then(|| PROVIDER.get().map(|b| b.as_ref())).flatten();
    search(text, dictionary, limit, on)
}

/// [`run`] with the online source given (tests pass a mock; `None` is offline).
pub fn run_with(model: &mut Model, op: Op, online: Option<&dyn Online>) -> Result<Out, Refusal> {
    match op {
        Op::Search { text, dictionary, limit } => search(&text, dictionary.as_deref(), limit, online),
        Op::Assign { targets, uri, props } => assign(model, &targets, &uri, &props),
        Op::Clear { targets, dictionary } => clear(model, &targets, dictionary.as_deref()),
        Op::Get { target } => {
            exists(model, std::slice::from_ref(&target))?;
            Ok(Out::Current(assigned(model, &target.0, target.1)))
        }
    }
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The bundled dictionary a name means: its short name or title, in any case and spacing.
fn find_dict(name: &str) -> Option<&'static Dictionary> {
    let n = norm(name);
    if n.is_empty() {
        return None;
    }
    dictionaries().iter().find(|d| norm(&d.name) == n || norm(&d.title) == n || norm(&d.title).starts_with(&n) && n.len() >= 4)
}

fn names() -> String {
    dictionaries().iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Rank of a class for the words of a search: 0 = no match. Every word must hit.
fn score(c: &Class, words: &[String]) -> u32 {
    let (name, code) = (c.name.to_lowercase(), c.code.to_lowercase());
    let mut total = 0;
    for w in words {
        let s = if name == *w || code == *w {
            100
        } else if name.starts_with(w.as_str()) || code.starts_with(w.as_str()) {
            60
        } else if name.contains(w.as_str()) || code.contains(w.as_str()) {
            40
        } else if c.synonyms.iter().any(|y| y.to_lowercase().contains(w.as_str())) {
            20
        } else {
            return 0;
        };
        total += s;
    }
    total
}

fn search(text: &str, dictionary: Option<&str>, limit: usize, online: Option<&dyn Online>) -> Result<Out, Refusal> {
    let text = clip(text);
    if text.is_empty() {
        return Err(refuse("empty_query", "the search text is empty", "type a word such as wall, door or fire"));
    }
    let dictionary = dictionary.map(str::trim).filter(|d| !d.is_empty());
    let dict = match dictionary {
        None => None,
        Some(d) => match find_dict(d) {
            Some(x) => Some(x),
            None if online.is_some() => None,
            None => {
                return Err(refuse(
                    "unknown_dictionary",
                    format!("no bundled dictionary '{d}'"),
                    format!("use one of: {}; the online lookup in Settings reaches more", names()),
                )
                .with("what", d)
                .with("list", names()))
            }
        },
    };
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    let limit = limit.clamp(1, LIMIT_MAX);
    let mut found: Vec<(u32, Hit)> = vec![];
    for d in dictionaries().iter().filter(|d| dictionary.is_none_or(|_| dict.is_some_and(|x| x.name == d.name))) {
        for c in &d.classes {
            let s = score(c, &words);
            if s > 0 {
                found.push((s, Hit { class: c.clone(), source: Source::Bundled }));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.class.name.cmp(&b.1.class.name)));
    let mut hits: Vec<Hit> = found.into_iter().map(|f| f.1).collect();
    let mut state = OnlineState::Off;
    if let Some(o) = online {
        // only the words and the dictionary leave the machine
        match o.search(&text, dict.map(|d| d.uri.as_str())) {
            Ok(list) => {
                state = OnlineState::Used;
                let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
                let seen = seen.get_or_insert_with(HashMap::new);
                for c in list {
                    if hits.iter().any(|h| h.class.uri == c.uri) {
                        continue;
                    }
                    if let (Some(want), None) = (dictionary, dict) {
                        if norm(&c.dictionary) != norm(want) {
                            continue;
                        }
                    }
                    seen.insert(c.uri.clone(), c.clone());
                    hits.push(Hit { class: c, source: Source::Online });
                }
            }
            Err(e) => state = OnlineState::Failed(e),
        }
    }
    hits.truncate(limit);
    Ok(Out::Found { hits, online: state })
}

/// The class a URI names: the bundled set, then what an online search returned.
pub fn class_of(uri: &str) -> Option<Class> {
    let uri = uri.trim();
    if let Some(c) = dictionaries().iter().flat_map(|d| &d.classes).find(|c| c.uri == uri) {
        return Some(c.clone());
    }
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(uri).cloned())
}

/// A hint for a URI no class has: a class with the same last segment, else how to find one.
fn unknown_uri_hint(uri: &str) -> String {
    let tail = uri.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_lowercase();
    let near: Vec<String> = dictionaries()
        .iter()
        .flat_map(|d| &d.classes)
        .filter(|c| !tail.is_empty() && (c.uri.to_lowercase().ends_with(&tail) || c.code.to_lowercase().replace(' ', "-") == tail))
        .take(3)
        .map(|c| c.uri.clone())
        .collect();
    if near.is_empty() {
        "search first (bsdd_search) and use the uri of a hit; the bundled set is small, and the online lookup in Settings finds more".into()
    } else {
        format!("did you mean {}?", near.join(" or "))
    }
}

fn exists(model: &Model, targets: &[(String, i64)]) -> Result<(), Refusal> {
    if targets.is_empty() {
        return Err(refuse("no_target", "no element is selected", "name the elements, such as wall:5"));
    }
    if targets.len() > TARGETS_MAX {
        return Err(refuse("too_many", format!("{} elements at once", targets.len()), format!("at most {TARGETS_MAX} per call"))
            .with("n", targets.len().to_string())
            .with("max", TARGETS_MAX.to_string()));
    }
    for (k, id) in targets {
        if !matches!(model.category_of(k, *id), Ok(Some(_))) {
            return Err(refuse("unknown_element", format!("there is no element {k}:{id}"), "list elements first and pass a reference such as wall:5")
                .with("what", format!("{k}:{id}")));
        }
    }
    Ok(())
}

fn safe_dict(d: &str) -> String {
    d.chars().map(|c| if c == '.' { '_' } else { c }).collect::<String>().trim().to_string()
}

/// `bSDD.<dictionary>.<field>`.
pub fn key(dictionary: &str, field: &str) -> String {
    format!("{PREFIX}{}.{field}", safe_dict(dictionary))
}

/// The property keys one class occupies.
pub fn keys(dictionary: &str) -> [String; 3] {
    [key(dictionary, URI), key(dictionary, CODE), key(dictionary, NAME)]
}

fn text_of(v: &Value) -> String {
    match v {
        Value::Text(t) => t.clone(),
        _ => String::new(),
    }
}

/// Classes on one element, by dictionary.
pub fn assigned(model: &Model, kind: &str, id: i64) -> Vec<Assigned> {
    let props = model.props(kind, id).unwrap_or_default();
    let mut by: BTreeMap<String, Assigned> = BTreeMap::new();
    for (k, v, _) in props {
        let Some(rest) = k.strip_prefix(PREFIX) else { continue };
        let Some((dict, field)) = rest.rsplit_once('.') else { continue };
        let a = by.entry(dict.to_string()).or_insert_with(|| Assigned {
            dictionary: dict.to_string(),
            uri: String::new(),
            code: String::new(),
            name: String::new(),
        });
        match field {
            URI => a.uri = text_of(&v),
            CODE => a.code = text_of(&v),
            NAME => a.name = text_of(&v),
            _ => {}
        }
    }
    by.into_values().filter(|a| !a.uri.is_empty()).collect()
}

fn value_of(p: &PropDef, raw: &str) -> Result<Value, Refusal> {
    let t = raw.trim();
    match p.kind {
        Kind::Text => Ok(Value::Text(t.to_string())),
        Kind::Bool => match t.to_lowercase().as_str() {
            "true" | "yes" | "1" => Ok(Value::Integer(1)),
            "false" | "no" | "0" => Ok(Value::Integer(0)),
            _ => Err(refuse("bad_value", format!("{} needs true or false, not '{t}'", p.key()), "write true or false")
                .with("kind", "bool")
                .with("what", p.key())
                .with("value", t)),
        },
        Kind::Number => t
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .map(Value::Real)
            .ok_or_else(|| {
                refuse("bad_value", format!("{} needs a number, not '{t}'", p.key()), "write a plain number such as 0.35")
                    .with("kind", "number")
                    .with("what", p.key())
                    .with("value", t)
            }),
    }
}

/// An assignment checked: the class and the property values as they will be written.
struct Planned {
    class: Class,
    values: Vec<(String, Value)>,
}

fn plan_assign(model: &Model, targets: &[(String, i64)], uri: &str, props: &BTreeMap<String, String>) -> Result<Planned, Refusal> {
    exists(model, targets)?;
    let class = class_of(uri).ok_or_else(|| {
        refuse("unknown_uri", format!("no bSDD class has the uri '{}'", uri.trim()), unknown_uri_hint(uri)).with("what", uri.trim())
    })?;
    // values first: a bad one refuses the whole call before anything is written
    let mut values: Vec<(String, Value)> = vec![];
    for (k, raw) in props {
        let k = k.trim();
        let def = class.properties.iter().find(|p| p.key() == k);
        if def.is_none() && !class.properties.is_empty() {
            let known: Vec<String> = class.properties.iter().take(8).map(PropDef::key).collect();
            return Err(refuse(
                "unknown_property",
                format!("class {} has no property '{k}'", class.code),
                format!("use one of: {}", known.join(", ")),
            )
            .with("class", class.code.clone())
            .with("what", k)
            .with("list", known.join(", ")));
        }
        if !k.contains('.') || k.starts_with('.') || k.ends_with('.') {
            return Err(refuse("bad_property", format!("'{k}' is not Set.Name"), "write the property as Set.Name, such as Pset_WallCommon.FireRating").with("what", k));
        }
        let v = match def {
            Some(d) => value_of(d, raw)?,
            None => Value::Text(raw.trim().to_string()),
        };
        values.push((k.to_string(), v));
    }
    Ok(Planned { class, values })
}

fn assign(model: &mut Model, targets: &[(String, i64)], uri: &str, props: &BTreeMap<String, String>) -> Result<Out, Refusal> {
    let Planned { class, values } = plan_assign(model, targets, uri, props)?;
    let [ku, kc, kn] = keys(&class.dictionary);
    let mut writes: Vec<PropWrite<'_>> = vec![];
    for (kind, id) in targets {
        for (k, v) in [(&ku, &class.uri), (&kc, &class.code), (&kn, &class.name)] {
            writes.push(PropWrite { kind, id: *id, key: k, value: Some((Value::Text(v.clone()), "")) });
        }
        for (k, v) in &values {
            writes.push(PropWrite { kind, id: *id, key: k, value: Some((v.clone(), "")) });
        }
    }
    model.set_props(&writes).map_err(|e| refuse("write_failed", e.to_string(), "nothing was changed").with("e", e.to_string()))?;
    Ok(Out::Assigned { elements: targets.len(), props: values.len(), class })
}

/// The property rows a clear removes and how many elements lose a class.
fn plan_clear(model: &Model, targets: &[(String, i64)], dictionary: Option<&str>) -> Result<(Vec<(String, i64, String)>, usize), Refusal> {
    exists(model, targets)?;
    let only = dictionary.map(str::trim).filter(|d| !d.is_empty()).map(|d| find_dict(d).map_or_else(|| d.to_string(), |x| x.name.clone()));
    let mut drop: Vec<(String, i64, String)> = vec![];
    let mut touched = 0;
    for (kind, id) in targets {
        let before = drop.len();
        for a in assigned(model, kind, *id) {
            if only.as_ref().is_none_or(|o| norm(o) == norm(&a.dictionary)) {
                for k in keys(&a.dictionary) {
                    drop.push((kind.clone(), *id, k));
                }
            }
        }
        touched += usize::from(drop.len() > before);
    }
    if drop.is_empty() {
        return Err(refuse("nothing_to_clear", "no selected element has a bSDD class", "assign a class first"));
    }
    Ok((drop, touched))
}

fn clear(model: &mut Model, targets: &[(String, i64)], dictionary: Option<&str>) -> Result<Out, Refusal> {
    let (drop, touched) = plan_clear(model, targets, dictionary)?;
    let writes: Vec<PropWrite<'_>> = drop.iter().map(|(k, id, key)| PropWrite { kind: k, id: *id, key, value: None }).collect();
    model.set_props(&writes).map_err(|e| refuse("write_failed", e.to_string(), "nothing was changed").with("e", e.to_string()))?;
    Ok(Out::Cleared { elements: touched })
}

/// Whether `op` would be accepted, without writing: the plan of an AI edit checks it on the copy.
pub fn check(model: &Model, op: &Op) -> Result<(), Refusal> {
    match op {
        Op::Assign { targets, uri, props } => plan_assign(model, targets, uri, props).map(|_| ()),
        Op::Clear { targets, dictionary } => plan_clear(model, targets, dictionary.as_deref()).map(|_| ()),
        Op::Get { target } => exists(model, std::slice::from_ref(target)),
        Op::Search { .. } => Ok(()),
    }
}

#[cfg(test)]
#[path = "bsdd_tests.rs"]
mod tests;
