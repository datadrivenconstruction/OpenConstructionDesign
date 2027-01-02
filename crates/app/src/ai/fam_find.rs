// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `family_find` and the numbers of a type of a known family: the project's families, the
//! person's library folder and the bundled ones. A family found here needs no new text, only
//! values, and the app sets them itself when the request already names all of them.

use super::fmt::{self, Out};
use super::session::{Core, Done};
use crate::complib::{self, Source};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_geom::component::{expr, Family, Kind, Param, Value};
use ddc_model::Model;
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};
use std::collections::HashSet;
use std::path::Path;

/// Rows of one reply.
pub const TOP: usize = 5;
/// Types and parameters named per row.
const ROW_TYPES: usize = 4;
const ROW_PARAMS: usize = 10;
/// A row scoring less than this part of the best one is noise.
const KEEP: f64 = 0.45;
/// Languages whose display names are read beside the interface's own.
const LANGS: [Lang; 5] = [Lang::En, Lang::Ru, Lang::De, Lang::Ja, Lang::Ar];

/// Words for one thing across languages; a family whose name holds one answers to all.
/// `stop`: words that name nothing.
#[derive(serde::Deserialize)]
struct Words {
    synonyms: Vec<Vec<String>>,
    stop: Vec<String>,
    /// Whole names for one family: a family named by one of them is named by all.
    #[serde(default)]
    phrases: Vec<Vec<String>>,
}

fn lexicon() -> &'static Words {
    static W: std::sync::OnceLock<Words> = std::sync::OnceLock::new();
    W.get_or_init(|| {
        serde_json::from_str(include_str!("../../data/family_words.json")).expect("family_words.json")
    })
}


#[derive(Clone, Debug)]
pub struct Known {
    pub fam: Family,
    pub source: Source,
    pub def: String,
    /// Project family: its types as (id, name).
    pub types: Vec<(i64, String)>,
}

/// Every known family once by name, the project's first, then the person's, then the bundled.
pub fn known(m: &Model, user: Option<&Path>) -> Vec<Known> {
    let mut out: Vec<Known> = vec![];
    for (id, _) in m.families().unwrap_or_default() {
        if let (Ok(fam), Ok(def)) = (m.family(id), m.family_def(id)) {
            let types = m.comp_types(id).unwrap_or_default();
            out.push(Known { fam, source: Source::Project, def, types });
        }
    }
    let mine = user.map(|d| complib::user_families(d).0).unwrap_or_default();
    let bundled = ddc_model::library_sources()
        .into_iter()
        .filter_map(|s| Some((Family::parse(s).ok()?, s.to_string())));
    let rest = mine
        .into_iter()
        .map(|(f, d, _)| (Source::User, f, d))
        .chain(bundled.map(|(f, d)| (Source::Builtin, f, d)));
    for (source, fam, def) in rest {
        if !out.iter().any(|k| same(&k.fam.name, &fam.name)) {
            out.push(Known { fam, source, def, types: vec![] });
        }
    }
    out
}

fn same(a: &str, b: &str) -> bool {
    ddc_ai::names::same(a, b)
}

/// The units, fittings and supports a designed plant is made of: a boiler or a strainer is
/// found and placed by hand too, at the sizes of these plants.
fn plant_families() -> &'static [(Family, String)] {
    static P: std::sync::OnceLock<Vec<(Family, String)>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let briefs = [
            json!({"kind": "boiler_house", "duty_kw": 250, "units": 2}),
            json!({"kind": "boiler_house", "duty_kw": 2000, "units": 2}),
            json!({"kind": "pumping_station", "flow_m3h": 60}),
            json!({"kind": "water_treatment", "flow_m3h": 40}),
        ];
        let mut out: Vec<(Family, String)> = vec![];
        for text in (2..=8).map(header) {
            if let Ok(f) = Family::parse(&text) {
                out.push((f, text));
            }
        }
        for made in briefs.iter().filter_map(|b| ddc_gen::plant::design(b).ok()) {
            for k in made.kit.families {
                if let Ok(f) = Family::parse(&k.text) {
                    if !out.iter().any(|o| o.0.name == f.name) {
                        out.push((f, k.text));
                    }
                }
            }
        }
        out
    })
}

/// A distribution header with `n` outlets; their spacing and the sizes are the type's.
fn header(n: usize) -> String {
    let mut s = format!(
        "family Distribution Header {n} outlets\ncategory equipment\n\
         param Spacing length type 250mm\nparam Diameter length type 150mm\n\
         param Outlet length type 50mm\nparam Stub length type 120mm\n\
         param Length length type = Spacing * {}\n\
         extrude Body circle(0, 0, Diameter / 2) z(0, Length) dir(x)\n\
         extrude Branch circle(Spacing, 0, Outlet / 2) z(0, Diameter / 2 + Stub) array({n}, Spacing, 0, 0)\n\
         symbol rect(0, -Diameter / 2, Length, Diameter / 2)\n\
         connector In pipe at(0, 0, 0) dir(-1, 0, 0) size(Diameter)\n",
        n + 1
    );
    for k in 1..=n {
        s.push_str(&format!("connector Out{k} pipe at(Spacing * {k}, 0, Diameter / 2 + Stub) dir(0, 0, 1) size(Outlet)\n"));
    }
    s.push_str("type \"DN150 x 50\" Diameter=150mm, Outlet=50mm\ntype \"DN200 x 80\" Diameter=200mm, Outlet=80mm, Spacing=300mm\n");
    s
}

/// `known` and the plant's own parts, for a search and for a type made by a family's name.
pub fn catalog(m: &Model, user: Option<&Path>) -> Vec<Known> {
    let mut out = known(m, user);
    for (f, def) in plant_families() {
        if !out.iter().any(|k| same(&k.fam.name, &f.name)) {
            out.push(Known { fam: f.clone(), source: Source::Builtin, def: def.clone(), types: vec![] });
        }
    }
    out
}

fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.to_lowercase().chars() {
        match c {
            '\u{451}' => out.push('\u{435}'),
            'ä' => out.push('a'),
            'ö' => out.push('o'),
            'ü' => out.push('u'),
            'ß' => out.push_str("ss"),
            c if c.is_alphanumeric() => out.push(c),
            // vowel signs and tone marks of Indic and Thai words are part of the word
            '\u{900}'..='\u{963}' | '\u{980}'..='\u{9FF}' | '\u{E00}'..='\u{E4E}' | '\u{200C}' => out.push(c),
            _ => out.push(' '),
        }
    }
    out
}

fn words(s: &str) -> Vec<String> {
    fold(s).split_whitespace().map(str::to_string).collect()
}

fn cjk(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x2E80..=0xD7FF | 0x0E00..=0x0EFF))
}

/// How well query word `q` is term `t`: inflection, a compound's last part, text without spaces.
fn hit(q: &str, t: &str) -> f64 {
    if q == t {
        return 1.0;
    }
    if cjk(q) || cjk(t) {
        let near = |a: &str, b: &str| b.chars().count() >= 2 && a.contains(b);
        return if near(q, t) || near(t, q) { 0.8 } else { 0.0 };
    }
    let (a, b): (Vec<char>, Vec<char>) = (q.chars().collect(), t.chars().collect());
    let (lo, hi) = (a.len().min(b.len()), a.len().max(b.len()));
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if common == lo && lo >= 3 && lo * 2 >= hi {
        return if hi - lo <= 2 { 0.7 } else { 0.4 };
    }
    if common >= 4 && hi - common <= 2 {
        return 0.6;
    }
    if b.len() >= 4 && q.ends_with(t) {
        return 0.5;
    }
    0.0
}

/// Display names of a family: its own and the translated ones of a bundled family.
fn names(f: &Family) -> Vec<String> {
    let mut out = vec![f.name.clone()];
    for l in LANGS.into_iter().chain([ddc_ui::i18n::current()]) {
        let n = crate::fam_label::family(l, &f.name);
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// Names of a family in every language of the interface, its own first.
fn all_names(f: &Family) -> Vec<String> {
    let mut out = vec![f.name.clone()];
    for &l in Lang::ALL {
        let n = crate::fam_label::family(l, &f.name);
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// What a family name of a request comes to in the catalog (project, library folder, bundled).
#[derive(Debug)]
pub enum Named<'a> {
    /// Its own name, its name in any language or a phrase of the lexicon («kitchen unit»).
    Is(&'a Known),
    /// No name fits; the best search row is the one to offer.
    Near(&'a Known),
    Unknown,
}

pub fn named<'a>(all: &'a [Known], want: &str) -> Named<'a> {
    let w = words(want);
    if w.is_empty() {
        return Named::Unknown;
    }
    // whole phrases, and one-word synonyms (fridge, refrigerator) as names of the same family
    let alias: Vec<Vec<String>> = lexicon()
        .phrases
        .iter()
        .chain(lexicon().synonyms.iter())
        .filter(|set| set.iter().any(|p| words(p) == w))
        .flat_map(|set| set.iter().map(|p| words(p)))
        .collect();
    let fits = |k: &&Known| {
        all_names(&k.fam).iter().any(|n| {
            let n = words(n);
            n == w || alias.contains(&n)
        })
    };
    if let Some(k) = all.iter().find(fits) {
        return Named::Is(k);
    }
    let best = rank(all.to_vec(), want, None, None).into_iter().next();
    match best.and_then(|b| all.iter().find(|k| k.fam.name == b.fam.name)) {
        Some(k) => Named::Near(k),
        None => Named::Unknown,
    }
}

/// A family name the project lacks, as the plan card reads it (`validate::conflict_words`).
pub fn missing(want: &str, near: Option<&Known>) -> String {
    let w = fmt::text(want);
    match near {
        Some(k) => format!("no family {w}; closest in the library: {}", k.fam.name),
        None => format!("no family {w}"),
    }
}

/// Refusal of a family name that is not in the catalog, naming the near one `k` as the action,
/// in the interface language; the family's own name stays in it for the model.
pub fn use_instead(want: &str, k: &Known) -> String {
    let label = crate::fam_label::family(ddc_ui::i18n::current(), &k.fam.name);
    let want = fmt::text(want);
    crate::tr("ux_library.ai_use_family", &[("want", &want), ("label", &label), ("name", &k.fam.name)])
}

/// Search terms of a family with their weight.
fn terms(k: &Known) -> Vec<(String, f64)> {
    let f = &k.fam;
    let own: Vec<String> = names(f).iter().flat_map(|n| words(n)).collect();
    let mut out: Vec<(String, f64)> = own.iter().map(|w| (w.clone(), 10.0)).collect();
    for set in &lexicon().synonyms {
        let set: Vec<String> = set.iter().map(|s| fold(s)).collect();
        if set.iter().any(|s| own.contains(s)) {
            out.extend(set.into_iter().map(|s| (s, 9.5)));
        }
    }
    out.extend(words(f.category.name()).into_iter().map(|w| (w, 4.0)));
    out.push((f.hosting.name().to_string(), 2.0));
    let ifc = f.ifc.0.to_lowercase();
    out.push((ifc.trim_start_matches("ifc").to_string(), 4.0));
    out.push((ifc, 6.0));
    for t in f.types.iter().map(|t| &t.name).chain(k.types.iter().map(|t| &t.1)) {
        out.extend(words(t).into_iter().map(|w| (w, 3.0)));
    }
    out.extend(numbers(f).iter().flat_map(|p| words(&p.name)).map(|w| (w, 1.5)));
    out
}

/// Type parameters a person or a model may set to a number.
pub fn numbers(f: &Family) -> Vec<&Param> {
    f.params.iter().filter(|p| settable(f, p) && !p.kind.is_text()).collect()
}

fn settable(f: &Family, p: &Param) -> bool {
    p.formula.is_none() && !f.ext.has_text_formula(&p.name)
}

/// The best `TOP` families for `query`, best first. Words met only as parameter or type names
/// find nothing by themselves.
pub fn rank(all: Vec<Known>, query: &str, category: Option<&str>, host: Option<&str>) -> Vec<Known> {
    let q: Vec<String> = words(query).into_iter().filter(|w| !lexicon().stop.contains(w)).collect();
    let pool: Vec<(Known, Vec<(String, f64)>)> = all
        .into_iter()
        .filter(|k| category.map_or(true, |c| same(c, k.fam.category.name()) || same(c, &k.fam.ifc.0)))
        .filter(|k| host.map_or(true, |h| same(h, k.fam.hosting.name())))
        .map(|k| {
            let t = terms(&k);
            (k, t)
        })
        .collect();
    let best = |t: &[(String, f64)], w: &str| {
        let zero = (0.0_f64, 0.0_f64);
        t.iter().map(|(x, p)| (hit(w, x) * p, *p)).fold(zero, |a, b| if b.0 > a.0 { b } else { a })
    };
    // a word many families hold says little about which one is meant
    let total = pool.len() as f64;
    let rare: Vec<f64> = q
        .iter()
        .map(|w| {
            let df = pool.iter().filter(|(_, t)| best(t, w).0 > 0.0).count() as f64;
            (1.0 + total / (1.0 + df)).ln()
        })
        .collect();
    let by_filter = q.is_empty() && (category.is_some() || host.is_some());
    let mut scored: Vec<(f64, Known)> = pool
        .into_iter()
        .filter_map(|(k, t)| {
            let got: Vec<(f64, f64)> = q.iter().map(|w| best(&t, w)).collect();
            if !got.iter().any(|g| g.1 >= 4.0) {
                return by_filter.then_some((0.0, k));
            }
            let n = words(&k.fam.name).len().max(1) as f64;
            let s: f64 = got.iter().zip(&rare).map(|(g, r)| g.0 * r).sum();
            // the shorter name is the plainer answer, the nearer source the surer one
            let near = match k.source {
                Source::Project => 0.02,
                Source::User => 0.01,
                Source::Builtin => 0.0,
            };
            Some((s * (1.0 + near) / (1.0 + 0.1 * (n - 1.0)), k))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.fam.name.cmp(&b.1.fam.name)));
    let top = scored.first().map_or(0.0, |s| s.0);
    scored.into_iter().filter(|s| s.0 >= top * KEEP).take(TOP).map(|s| s.1).collect()
}

fn unit(k: Kind) -> &'static str {
    match k {
        Kind::Length => " m",
        Kind::Area => " m2",
        Kind::Volume => " m3",
        Kind::Angle => " rad",
        Kind::Bool => " yes/no",
        _ => "",
    }
}

/// "Width 1.4 m [0.6..2.4]": the value the family starts from and its allowed range.
pub(super) fn param_row(f: &Family, p: &Param) -> String {
    let def = match &p.default {
        Value::Num(x) => fmt::num(*x).to_string(),
        Value::Text(t) => t.clone(),
    };
    let mut s = format!("{} {def}{}", f.label(&p.name), unit(p.kind));
    if let Some(l) = f.limits.iter().find(|l| l.param == p.name) {
        let b = |x: Option<f64>| x.map_or(String::new(), |x| fmt::num(x).to_string());
        s.push_str(&format!(" [{}..{}]", b(l.min), b(l.max)));
    }
    s
}

pub fn row(k: &Known) -> J {
    let f = &k.fam;
    let types: Vec<String> = if k.source == Source::Project {
        k.types.iter().take(ROW_TYPES).map(|(id, n)| format!("{n} comp_type:{id}")).collect()
    } else {
        f.types.iter().take(ROW_TYPES).map(|t| t.name.clone()).collect()
    };
    let params: Vec<String> = numbers(f).into_iter().take(ROW_PARAMS).map(|p| param_row(f, p)).collect();
    let source = match k.source {
        Source::Project => "project",
        Source::User => "user",
        Source::Builtin => "bundled",
    };
    json!({
        "family": f.name, "source": source, "category": f.category.name(), "host": f.hosting.name(),
        "ifc": f.ifc.0, "types": types, "params": params,
    })
}

pub fn family_find(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let query = a["query"].as_str().unwrap_or_default();
    let all = catalog(&c.ed.model, complib::user_dir().as_deref());
    let found = rank(all, query, a["category"].as_str(), a["host"].as_str());
    let rows: Vec<J> = found.iter().map(row).collect();
    let next = if rows.is_empty() {
        "no known family fits: read family_reference and write one"
    } else {
        "new size: create_elements cat comp_type items [{name, family, values: {param: number}}] in SI; \
         it loads the family too"
    };
    let mut o = Out::new(c.max_chars);
    o.put("families", &json!(rows));
    o.put_own("next", &json!(next));
    Ok(o.finish().into())
}

/// What a new type of a known family takes.
#[derive(Debug)]
pub struct TypeValues {
    pub family: String,
    pub values: Vec<(String, Value)>,
    /// Text to load first; `None` when the project has the family.
    pub def: Option<String>,
}

/// The values of a new type checked against its family. `None`: the family is not known here (an
/// earlier plan item may still define it). An unknown parameter is refused with the valid names.
pub fn type_values(all: &[Known], family: &str, values: &J) -> Result<Option<TypeValues>, String> {
    let Some(k) = all.iter().find(|k| same(&k.fam.name, family)) else {
        return Ok(None);
    };
    let f = &k.fam;
    let bad = |why: String| CmdError::wire(ErrorCode::InvalidArgs, why);
    let mut out = vec![];
    for (name, v) in values.as_object().into_iter().flatten() {
        let p = f
            .params
            .iter()
            .find(|p| p.name == *name)
            .or_else(|| f.params.iter().find(|p| p.name.eq_ignore_ascii_case(name)))
            .or_else(|| f.param_shown(name));
        let Some(p) = p.filter(|p| settable(f, p)) else {
            let have: Vec<String> =
                f.params.iter().filter(|p| settable(f, p)).map(|p| fmt::text(f.label(&p.name))).collect();
            return Err(bad(format!(
                "values.{}: family {} has no such parameter to set; valid names: {}",
                fmt::text(name),
                fmt::text(&f.name),
                have.join(", ")
            )));
        };
        let wrong = |got: &str| {
            let need = p.kind.name();
            bad(format!("values.{}: {} is not a {need} (a number in SI, or text with a unit)", p.name, fmt::text(got)))
        };
        let val = match v {
            J::Bool(b) if p.kind == Kind::Bool => Value::Num(f64::from(u8::from(*b))),
            J::Number(n) if !p.kind.is_text() => Value::Num(n.as_f64().unwrap_or(f64::NAN)),
            J::String(s) if p.kind.is_text() => Value::Text(fmt::visible(s)),
            J::String(s) => Value::Num(measure(p, s).ok_or_else(|| wrong(s))?),
            other => return Err(wrong(&other.to_string())),
        };
        out.push((p.name.clone(), val));
    }
    f.resolve(&out, &[]).map_err(|e| bad(format!("values: {}", fmt::text(&e.to_string()))))?;
    let def = (k.source != Source::Project).then(|| k.def.clone());
    Ok(Some(TypeValues { family: f.name.clone(), values: out, def }))
}

/// "1800mm" in SI; a bare number fits only a parameter without a dimension.
fn measure(p: &Param, s: &str) -> Option<f64> {
    let v = expr::parse(s.trim()).ok()?.eval(&|_| None).ok()?;
    (v.d == p.kind.dim()).then_some(v.v)
}

/// A request that is a known family's name and its values, nothing else: "Desk Width=1800mm
/// Depth=700mm". Answers the `create_elements` call, so no model is needed.
pub fn exact(all: &[Known], text: &str) -> Option<J> {
    const UNITS: [&str; 6] = ["mm", "cm", "m", "in", "ft", "deg"];
    if !text.contains('=') || text.chars().count() > 300 {
        return None;
    }
    let text = text.replace([';', '\n'], " ").replace(", ", " ").replace('=', " = ");
    let mut tok: Vec<&str> = text.split_whitespace().collect();
    let mut sets: Vec<(String, String)> = vec![];
    while let Some(i) = tok.iter().position(|t| *t == "=") {
        let (k, v) = (tok.get(i.checked_sub(1)?)?.to_string(), tok.get(i + 1)?.to_string());
        let unit = tok.get(i + 2).copied().filter(|u| UNITS.contains(u));
        sets.push((k, format!("{v}{}", unit.unwrap_or_default())));
        tok.drain(i - 1..i + 2 + usize::from(unit.is_some()));
    }
    let name = words(&tok.join(" "));
    let mut fit = all.iter().filter(|k| !name.is_empty() && names(&k.fam).iter().any(|n| words(n) == name));
    let (Some(k), None) = (fit.next(), fit.next()) else {
        return None;
    };
    let values: serde_json::Map<String, J> = sets.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    if values.len() != sets.len() {
        return None;
    }
    let values = J::Object(values);
    type_values(all, &k.fam.name, &values).ok()??;
    let label: Vec<String> = sets.iter().map(|(k, v)| format!("{k} {v}")).collect();
    Some(json!({
        "title": k.fam.name, "why": "", "cat": "comp_type",
        "items": [{ "name": label.join(", "), "family": k.fam.name, "values": values }],
    }))
}

/// `made` without repeats and without what the person's library folder already holds.
pub fn to_keep(made: Vec<String>, user: Option<&Path>) -> Vec<String> {
    let mut have: HashSet<String> = HashSet::new();
    if !made.is_empty() {
        let mine = user.map(|d| complib::user_families(d).0).unwrap_or_default();
        have.extend(mine.into_iter().map(|e| e.0.name.to_lowercase()));
    }
    made.into_iter().filter(|n| have.insert(n.to_lowercase())).collect()
}

#[cfg(test)]
mod header_tests {
    use super::*;

    #[test]
    fn a_header_has_as_many_connectors_as_its_outlets() {
        for n in [2, 5, 8] {
            let f = Family::parse(&header(n)).unwrap();
            assert_eq!(f.connectors.len(), n + 1);
            f.resolve(&[("Spacing".into(), Value::Num(0.4))], &[]).unwrap();
        }
    }
}

#[cfg(test)]
#[path = "fam_find_tests.rs"]
mod tests;
