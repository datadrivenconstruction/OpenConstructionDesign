// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Load combinations as data: the factors, psi values and rules of a design code live in
//! `data/combos/*.json` (each value with its source and clause); this module only expands
//! them over the defined load cases, picks the governing combination per member and writes
//! the report section. Engines: `en1990` (leading + accompanying actions, psi by category)
//! and `formula` (fixed formulas over load symbols, ASCE 7 style).
//!
//! Cases of one category are alternatives (one at a time); categories of one action group
//! act together. Any accompanying action may also be absent ("not acting"), so each rule
//! expands to every presence pattern; duplicates are removed.

use std::collections::{BTreeMap, BTreeSet};

use ddc_fem::Solution;
use serde_json::{Map, Value as J};

use crate::Issue;

/// Shown beside every generated combination, governing result and report section.
pub const CHECK_NOTE: &str = "Check by a qualified engineer";
/// Upper bound of generated combinations; beyond it the generator stops with an issue.
pub const MAX_COMBOS: usize = 5000;

const FILES: [(&str, &str); 11] = [
    ("en1990_eu", include_str!("../data/combos/en1990_eu.json")),
    ("en1990_uk", include_str!("../data/combos/en1990_uk.json")),
    ("en1990_fi", include_str!("../data/combos/en1990_fi.json")),
    ("en1990_no", include_str!("../data/combos/en1990_no.json")),
    ("ntc2018_it", include_str!("../data/combos/ntc2018_it.json")),
    ("asce7_lrfd", include_str!("../data/combos/asce7_lrfd.json")),
    ("asce7_asd", include_str!("../data/combos/asce7_asd.json")),
    ("cte_es", include_str!("../data/combos/cte_es.json")),
    ("bsl_jp", include_str!("../data/combos/bsl_jp.json")),
    ("cirsoc301_ar", include_str!("../data/combos/cirsoc301_ar.json")),
    ("nbc_ca", include_str!("../data/combos/nbc_ca.json")),
];

/// Countries whose code follows EN 1990 but whose national annex has no free official text
/// that could be checked yet (au and tw: no package at all for the same reason).
const EN_FALLBACK: [&str; 2] = ["at", "nl"];

/// A defined load case as the generator sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct CaseIn {
    pub id: i64,
    pub name: String,
    pub category: String,
}

/// One generated combination; factors are rounded to 1e-6.
#[derive(Clone, Debug, PartialEq)]
pub struct GenCombo {
    pub name: String,
    /// One of `ddc_model::COMBO_STATES`.
    pub state: String,
    /// `<package>:<rule id>` plus the leading action, e.g. `en1990-uk:6.10b lead=wind`.
    pub rule: String,
    /// Source and clause of the rule.
    pub cite: String,
    /// (load case id, factor), ordered by case id.
    pub terms: Vec<(i64, f64)>,
    pub check: &'static str,
}

/// A package with its base merged in.
#[derive(Clone, Debug)]
pub struct Package {
    pub id: String,
    pub title: String,
    pub status: String,
    pub engine: String,
    pub countries: Vec<String>,
    // Value, not Map: indexing a missing key gives Null instead of a panic.
    j: J,
}

fn raw() -> Vec<Map<String, J>> {
    FILES
        .iter()
        .map(|(n, s)| match serde_json::from_str::<J>(s) {
            Ok(J::Object(m)) => m,
            _ => panic!("data/combos/{n}.json is not a JSON object"),
        })
        .collect()
}

fn merge(base: &Map<String, J>, over: &Map<String, J>) -> Map<String, J> {
    let mut m = base.clone();
    for (k, v) in over {
        match (k.as_str(), m.get_mut(k), v) {
            ("psi" | "sources" | "params", Some(J::Object(b)), J::Object(o)) => {
                for (kk, vv) in o {
                    b.insert(kk.clone(), vv.clone());
                }
            }
            ("rules_patch", _, J::Object(p)) => {
                if let Some(J::Array(rules)) = m.get_mut("rules") {
                    for r in rules.iter_mut() {
                        let id = r["id"].as_str().unwrap_or("").to_string();
                        if let (Some(J::Object(fields)), J::Object(rm)) = (p.get(&id), r) {
                            for (kk, vv) in fields {
                                rm.insert(kk.clone(), vv.clone());
                            }
                        }
                    }
                }
            }
            ("drop_rules", _, J::Array(ids)) => {
                if let Some(J::Array(rules)) = m.get_mut("rules") {
                    rules.retain(|r| !ids.contains(&r["id"]));
                }
            }
            _ => {
                m.insert(k.clone(), v.clone());
            }
        }
    }
    m.remove("rules_patch");
    m.remove("drop_rules");
    m
}

fn s(j: &J) -> String {
    j.as_str().unwrap_or("").to_string()
}

/// Every package, bases merged.
pub fn packages() -> Vec<Package> {
    let all = raw();
    let by_id = |id: &str| all.iter().find(|m| m["id"] == id).cloned();
    all.iter()
        .map(|m| {
            let mut chain = vec![m.clone()];
            while let Some(b) = chain.last().and_then(|x| x.get("base")).and_then(J::as_str).map(String::from) {
                chain.push(by_id(&b).unwrap_or_else(|| panic!("missing base package {b}")));
            }
            let mut j = chain.pop().unwrap();
            while let Some(o) = chain.pop() {
                j = merge(&j, &o);
            }
            Package {
                id: s(&j["id"]),
                title: s(&j["title"]),
                status: s(&j["status"]),
                engine: s(&j["engine"]),
                countries: j["countries"]
                    .as_array()
                    .map(|a| a.iter().map(s).collect())
                    .unwrap_or_default(),
                j: J::Object(j),
            }
        })
        .collect()
}

pub fn package(id: &str) -> Option<Package> {
    packages().into_iter().find(|p| p.id == id)
}

/// Default package of a country profile id (`uk`, `fi`, `us`, ...); EN 1990 countries without
/// national annex data get the recommended values and a warning.
pub fn package_for_country(country: &str) -> (Option<Package>, Vec<Issue>) {
    let c = country.to_ascii_lowercase();
    if let Some(p) = packages().into_iter().find(|p| p.countries.iter().any(|x| *x == c)) {
        return (Some(p), vec![]);
    }
    if EN_FALLBACK.contains(&c.as_str()) {
        let note = "national annex values are not in the data yet: EN 1990 recommended values used";
        return (package("en1990-eu"), vec![Issue::warn("combo_na_missing", c, note)]);
    }
    (None, vec![Issue::warn("combo_no_package", c, "no load combination package for this country")])
}

impl Package {
    pub fn note(&self) -> String {
        s(&self.j["note"])
    }

    fn cite(&self, r: &J) -> String {
        let src = s(&r["source"]);
        let title = s(&self.j["sources"][&src]["title"]);
        format!("{title}, {}", s(&r["clause"]))
    }

    /// Parameters the rules use, with defaults where the data gives one.
    pub fn params(&self) -> BTreeMap<String, Option<f64>> {
        let mut o = BTreeMap::new();
        if let Some(J::Object(p)) = self.j.get("params") {
            for (k, v) in p {
                o.insert(k.clone(), v["default"].as_f64());
            }
        }
        o
    }

    /// (psi0, psi1, psi2) of a category, if the package lists it.
    pub fn psi(&self, category: &str) -> Option<[f64; 3]> {
        let v = self.j["psi"][category]["v"].as_array()?;
        Some([v[0].as_f64()?, v[1].as_f64()?, v[2].as_f64()?])
    }

    /// Expands the rules over the cases. `params` overrides the data defaults.
    pub fn generate(
        &self,
        cases: &[CaseIn],
        params: &BTreeMap<String, f64>,
    ) -> (Vec<GenCombo>, Vec<Issue>) {
        let mut vars: BTreeMap<String, f64> = self.params().into_iter().filter_map(|(k, v)| Some((k, v?))).collect();
        for (k, v) in params {
            vars_insert(&mut vars, k, *v);
        }
        let mut g = Gen { out: vec![], seen: BTreeSet::new(), issues: vec![], full: false };
        match self.engine.as_str() {
            "en1990" => self.gen_en(cases, &vars, &mut g),
            "formula" => self.gen_formula(cases, &vars, &mut g),
            e => g.issues.push(Issue::block("combo_engine", self.id.clone(), format!("unknown engine {e}"))),
        }
        let mut n: BTreeMap<String, usize> = BTreeMap::new();
        for c in &mut g.out {
            let k = n.entry(c.state.clone()).or_default();
            *k += 1;
            c.name = format!("{} {}", state_label(&c.state), k);
        }
        (g.out, g.issues)
    }

    fn gen_en(&self, cases: &[CaseIn], vars: &BTreeMap<String, f64>, g: &mut Gen) {
        let groups = &self.j["groups"];
        let perm: Vec<i64> = cases.iter().filter(|c| c.category == "permanent").map(|c| c.id).collect();
        // action group -> category -> cases
        let mut act: BTreeMap<String, BTreeMap<String, Vec<i64>>> = BTreeMap::new();
        for c in cases {
            if c.category == "permanent" || c.category == "accidental" || c.category == "seismic" {
                continue;
            }
            match groups[&c.category].as_str() {
                Some(gr) if self.psi(&c.category).is_some() => {
                    act.entry(gr.into()).or_default().entry(c.category.clone()).or_default().push(c.id)
                }
                _ => g.issues.push(Issue::warn(
                    "combo_category",
                    format!("lc:{}", c.id),
                    format!("category {} is not covered by {}: case left out", c.category, self.id),
                )),
            }
        }
        let excl: Vec<(String, String)> = self.j["exclusive"]
            .as_array()
            .map(|a| a.iter().map(|e| (s(&e["a"]), s(&e["b"]))).collect())
            .unwrap_or_default();
        let rules = self.j["rules"].as_array().cloned().unwrap_or_default();
        for r in &rules {
            let id = s(&r["id"]);
            let ev = |k: &J| -> Option<f64> { eval(k.as_str()?, vars) };
            let (Some(gs), Some(gi)) = (ev(&r["g"][0]), ev(&r["g"][1])) else {
                g.issues.push(Issue::warn("combo_param", id.clone(), "a factor needs a parameter"));
                continue;
            };
            let factor = |part: &J, cat: &str| -> Option<f64> {
                if part.is_null() {
                    return Some(0.0);
                }
                let f = ev(&part["f"])?;
                Some(match part["psi"].as_u64() {
                    Some(k) => f * self.psi(cat)?[k as usize],
                    None => f,
                })
            };
            let special = s(&r["special"]);
            let specials: Vec<Option<(i64, String)>> = if special.is_empty() {
                vec![None]
            } else {
                let v: Vec<_> = cases
                    .iter()
                    .filter(|c| c.category == special)
                    .map(|c| Some((c.id, c.name.clone())))
                    .collect();
                if v.is_empty() {
                    continue;
                }
                v
            };
            let leads: Vec<Option<&String>> = if r["lead"].is_null() || act.is_empty() {
                vec![None]
            } else {
                act.keys().map(Some).collect()
            };
            let cite = self.cite(r);
            let gfs = if gs == gi { vec![gs] } else { vec![gs, gi] };
            for sp in &specials {
                for lead in &leads {
                    for &gf in &gfs {
                        let mut base: Vec<(i64, f64)> = perm.iter().map(|c| (*c, gf)).collect();
                        if let Some((c, _)) = sp {
                            base.push((*c, 1.0));
                        }
                        // slots: one per category; lead categories must be present together
                        let mut slots: Vec<Slot> = vec![];
                        let mut bad = false;
                        for (gr, cats) in &act {
                            let is_lead = Some(gr) == *lead;
                            for (cat, ids) in cats {
                                let part = if is_lead { &r["lead"] } else { &r["acc"] };
                                let Some(f) = factor(part, cat) else {
                                    bad = true;
                                    continue;
                                };
                                slots.push(Slot { cat: cat.clone(), ids: ids.clone(), f, optional: !is_lead });
                            }
                        }
                        if bad {
                            g.issues.push(Issue::warn("combo_param", id.clone(), "a factor needs a parameter"));
                        }
                        let mut label = format!("{}:{}", self.id, id);
                        if let Some(l) = lead {
                            label.push_str(&format!(" lead={l}"));
                        }
                        if let Some((_, n)) = sp {
                            label.push_str(&format!(" with {n}"));
                        }
                        g.expand(&base, &slots, &excl, &s(&r["state"]), &label, &cite);
                    }
                }
            }
        }
    }

    fn gen_formula(&self, cases: &[CaseIn], vars: &BTreeMap<String, f64>, g: &mut Gen) {
        let sym = &self.j["symbols"];
        for c in cases {
            if sym[&c.category].as_str().is_none() {
                g.issues.push(Issue::warn(
                    "combo_category",
                    format!("lc:{}", c.id),
                    format!("category {} is not covered by {}: case left out", c.category, self.id),
                ));
            }
        }
        let rules = self.j["rules"].as_array().cloned().unwrap_or_default();
        'rule: for r in &rules {
            let id = s(&r["id"]);
            let terms = r["terms"].as_array().cloned().unwrap_or_default();
            let acting = |t: &J| {
                let syms: Vec<&str> = t["sym"].as_str().unwrap_or("").split('|').collect();
                cases.iter().any(|c| sym[&c.category].as_str().is_some_and(|x| syms.contains(&x)))
            };
            // a rule whose required action has no case is not checked for parameters
            if terms.iter().any(|t| t["req"].as_bool() == Some(true) && !acting(t)) {
                continue;
            }
            let mut base = vec![];
            let mut slots = vec![];
            for t in r["terms"].as_array().into_iter().flatten() {
                let syms: Vec<&str> = t["sym"].as_str().unwrap_or("").split('|').collect();
                let req = t["req"].as_bool().unwrap_or(false);
                let mut by_cat: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
                for c in cases {
                    if sym[&c.category].as_str().is_some_and(|x| syms.contains(&x)) {
                        by_cat.entry(c.category.as_str()).or_default().push(c.id);
                    }
                }
                if by_cat.is_empty() {
                    if req {
                        continue 'rule;
                    }
                    continue;
                }
                let Some(f) = eval(t["f"].as_str().unwrap_or(""), vars) else {
                    let note = format!("factor {} needs a parameter value", s(&t["f"]));
                    g.issues.push(Issue::warn("combo_param", format!("{}:{id}", self.id), note));
                    continue 'rule;
                };
                if syms == ["D"] {
                    base.extend(by_cat.values().flatten().map(|c| (*c, f)));
                } else if syms.len() == 1 {
                    for (cat, ids) in by_cat {
                        slots.push(Slot { cat: cat.into(), ids, f, optional: !req });
                    }
                } else {
                    // alternatives across symbols: one case of all of them, or none
                    let ids: Vec<i64> = by_cat.values().flatten().copied().collect();
                    slots.push(Slot { cat: t["sym"].as_str().unwrap_or("").into(), ids, f, optional: !req });
                }
            }
            g.expand(&base, &slots, &[], &s(&r["state"]), &format!("{}:{id}", self.id), &self.cite(r));
        }
    }
}

fn vars_insert(m: &mut BTreeMap<String, f64>, k: &str, v: f64) {
    m.insert(k.to_string(), v);
}

fn state_label(s: &str) -> &str {
    match s {
        "uls" => "ULS",
        "sls_char" => "SLS char",
        "sls_freq" => "SLS freq",
        "sls_qp" => "SLS qp",
        "accidental" => "ACC",
        "seismic" => "SEIS",
        x => x,
    }
}

struct Slot {
    cat: String,
    ids: Vec<i64>,
    f: f64,
    /// May be absent (not acting).
    optional: bool,
}

struct Gen {
    out: Vec<GenCombo>,
    seen: BTreeSet<(String, Vec<(i64, i64)>)>,
    issues: Vec<Issue>,
    full: bool,
}

pub fn round6(x: f64) -> f64 {
    let r = (x * 1e6).round() / 1e6;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

impl Gen {
    fn expand(
        &mut self,
        base: &[(i64, f64)],
        slots: &[Slot],
        excl: &[(String, String)],
        state: &str,
        rule: &str,
        cite: &str,
    ) {
        let mut pick = vec![0usize; slots.len()];
        // pick[k] = 0 -> absent (optional slots), i -> ids[i-1]
        for (k, sl) in slots.iter().enumerate() {
            pick[k] = usize::from(!sl.optional);
        }
        loop {
            if self.full {
                return;
            }
            let present = |cat: &str| slots.iter().zip(&pick).any(|(s, p)| s.cat == cat && *p > 0);
            if !excl.iter().any(|(a, b)| present(a) && present(b)) {
                let mut t: BTreeMap<i64, f64> = BTreeMap::new();
                for (c, f) in base {
                    *t.entry(*c).or_default() += f;
                }
                for (sl, p) in slots.iter().zip(&pick) {
                    if *p > 0 {
                        *t.entry(sl.ids[p - 1]).or_default() += sl.f;
                    }
                }
                let terms: Vec<(i64, f64)> =
                    t.into_iter().map(|(c, f)| (c, round6(f))).filter(|x| x.1 != 0.0).collect();
                let key: Vec<(i64, i64)> = terms.iter().map(|(c, f)| (*c, (f * 1e6) as i64)).collect();
                if !terms.is_empty() && self.seen.insert((state.to_string(), key)) {
                    if self.out.len() >= MAX_COMBOS {
                        self.full = true;
                        let note = format!("more than {MAX_COMBOS} combinations: reduce load cases");
                        self.issues.push(Issue::block("combo_limit", "global", note));
                        return;
                    }
                    self.out.push(GenCombo {
                        name: String::new(),
                        state: state.to_string(),
                        rule: rule.to_string(),
                        cite: cite.to_string(),
                        terms,
                        check: CHECK_NOTE,
                    });
                }
            }
            // next pattern (odometer)
            let mut k = 0;
            loop {
                if k == slots.len() {
                    return;
                }
                pick[k] += 1;
                if pick[k] <= slots[k].ids.len() {
                    break;
                }
                pick[k] = usize::from(!slots[k].optional);
                k += 1;
            }
        }
    }
}

/// Evaluates `+ - * /`, parentheses, numbers and parameter names.
pub fn eval(src: &str, vars: &BTreeMap<String, f64>) -> Option<f64> {
    let t: Vec<char> = src.chars().filter(|c| !c.is_whitespace()).collect();
    let mut p = 0;
    let v = expr(&t, &mut p, vars)?;
    (p == t.len()).then_some(v)
}

fn expr(t: &[char], p: &mut usize, v: &BTreeMap<String, f64>) -> Option<f64> {
    let mut a = term(t, p, v)?;
    while *p < t.len() && (t[*p] == '+' || t[*p] == '-') {
        let op = t[*p];
        *p += 1;
        let b = term(t, p, v)?;
        a = if op == '+' { a + b } else { a - b };
    }
    Some(a)
}

fn term(t: &[char], p: &mut usize, v: &BTreeMap<String, f64>) -> Option<f64> {
    let mut a = atom(t, p, v)?;
    while *p < t.len() && (t[*p] == '*' || t[*p] == '/') {
        let op = t[*p];
        *p += 1;
        let b = atom(t, p, v)?;
        a = if op == '*' { a * b } else { a / b };
    }
    Some(a)
}

fn atom(t: &[char], p: &mut usize, v: &BTreeMap<String, f64>) -> Option<f64> {
    let c = *t.get(*p)?;
    if c == '(' {
        *p += 1;
        let x = expr(t, p, v)?;
        (t.get(*p) == Some(&')')).then(|| *p += 1)?;
        return Some(x);
    }
    if c == '-' {
        *p += 1;
        return atom(t, p, v).map(|x| -x);
    }
    let st = *p;
    if c.is_ascii_digit() || c == '.' {
        while *p < t.len() && (t[*p].is_ascii_digit() || t[*p] == '.') {
            *p += 1;
        }
        return t[st..*p].iter().collect::<String>().parse().ok();
    }
    while *p < t.len() && (t[*p].is_ascii_alphanumeric() || t[*p] == '_') {
        *p += 1;
    }
    v.get(&t[st..*p].iter().collect::<String>()).copied()
}

/// Model row of a generated combination (`generated`, rule and source set).
pub fn to_model(c: &GenCombo) -> ddc_model::LoadCombo {
    ddc_model::LoadCombo {
        id: 0,
        name: c.name.clone(),
        state: c.state.clone(),
        generated: true,
        rule: Some(c.rule.clone()),
        locked: false,
        src: "generated".into(),
        terms: c.terms.clone(),
    }
}

/// Replaces the unlocked generated combinations of the model by `combos`; hand-made and
/// locked ones stay. Returns the new ids.
pub fn apply(model: &mut ddc_model::Model, combos: &[GenCombo]) -> Result<Vec<i64>, ddc_model::Error> {
    for c in model.load_combos()? {
        if c.generated && !c.locked {
            model.delete_load_combo(c.id, "generated")?;
        }
    }
    let taken: BTreeSet<String> = model.load_combos()?.into_iter().map(|c| c.name).collect();
    let mut ids = vec![];
    for c in combos {
        let mut row = to_model(c);
        if taken.contains(&row.name) {
            row.name = format!("{} (gen)", row.name);
        }
        ids.push(model.add_load_combo(&row)?);
    }
    Ok(ids)
}

/// Generator input from the model's load cases.
pub fn cases_of(model: &ddc_model::Model) -> Result<Vec<CaseIn>, ddc_model::Error> {
    let mut v: Vec<CaseIn> = model
        .load_cases()?
        .into_iter()
        .map(|c| CaseIn { id: c.id, name: c.name, category: c.category })
        .collect();
    v.sort_by_key(|c| c.id);
    Ok(v)
}

/// Internal force names of `ddc_fem::Diagram::f`.
pub const EFFECTS: [&str; 6] = ["N", "Vy", "Vz", "T", "My", "Mz"];

/// Largest absolute internal force of one kind in a member over the given combinations.
#[derive(Clone, Debug, PartialEq)]
pub struct Governing {
    pub member: usize,
    /// Index into [`EFFECTS`].
    pub effect: usize,
    /// Signed value at the governing station.
    pub value: f64,
    pub x: f64,
    /// Index into `Solution::combos`.
    pub combo: usize,
    pub check: &'static str,
}

/// Governing combination per member and internal force among `combos` (indices into
/// `sol.combos`). Ties keep the first combination. Zero effects are left out.
pub fn governing(sol: &Solution, combos: &[usize]) -> Vec<Governing> {
    let members = combos.iter().filter_map(|i| sol.combos.get(*i)).map(|c| c.diagrams.len()).max();
    let mut out = vec![];
    for m in 0..members.unwrap_or(0) {
        for e in 0..6 {
            let mut best: Option<Governing> = None;
            for &ci in combos {
                let Some(d) = sol.combos.get(ci).and_then(|c| c.diagrams.get(m)) else { continue };
                for (x, f) in d.x.iter().zip(&d.f) {
                    if f[e].abs() > best.as_ref().map_or(0.0, |b| b.value.abs()) {
                        let value = f[e];
                        best = Some(Governing { member: m, effect: e, value, x: *x, combo: ci, check: CHECK_NOTE });
                    }
                }
            }
            out.extend(best);
        }
    }
    out
}

fn fmt_terms(c: &GenCombo, names: &BTreeMap<i64, String>) -> String {
    let parts: Vec<String> = c
        .terms
        .iter()
        .map(|(id, f)| format!("{f} {}", names.get(id).cloned().unwrap_or_else(|| format!("lc:{id}"))))
        .collect();
    parts.join(" + ")
}

/// Markdown report section: package, generated combinations, governing results.
/// `combo_names[i]` names `Solution::combos[i]`; `member_names[m]` names member `m`.
pub fn report_section(
    pkg: &Package,
    cases: &[CaseIn],
    combos: &[GenCombo],
    gov: &[Governing],
    combo_names: &[String],
    member_names: &[String],
) -> String {
    let names: BTreeMap<i64, String> = cases.iter().map(|c| (c.id, c.name.clone())).collect();
    let mut o = String::from("## Load combinations\n\n");
    o.push_str(&format!("**{CHECK_NOTE}.** Generated from the defined load cases.\n\n"));
    o.push_str(&format!("Package: {} ({}), status: {}.\n", pkg.title, pkg.id, pkg.status));
    let note = pkg.note();
    if !note.is_empty() {
        o.push_str(&format!("Note: {note}.\n"));
    }
    o.push_str("\n| Name | State | Rule | Combination | Source |\n|---|---|---|---|---|\n");
    for c in combos {
        let t = fmt_terms(c, &names);
        let row = [c.name.as_str(), c.state.as_str(), c.rule.as_str(), t.as_str(), c.cite.as_str()]
            .map(|x| x.replace('|', "/"));
        o.push_str(&format!("| {} |\n", row.join(" | ")));
    }
    if !gov.is_empty() {
        o.push_str("\n### Governing combination per member\n\n");
        o.push_str("| Member | Force | Value | x, m | Combination | Status |\n|---|---|---|---|---|---|\n");
        for g in gov {
            let m = member_names.get(g.member).cloned().unwrap_or_else(|| g.member.to_string());
            let c = combo_names.get(g.combo).cloned().unwrap_or_else(|| g.combo.to_string());
            o.push_str(&format!(
                "| {} | {} | {:.4e} | {:.3} | {} | {} |\n",
                m.replace('|', "/"),
                EFFECTS[g.effect],
                g.value,
                g.x,
                c.replace('|', "/"),
                g.check
            ));
        }
    }
    o
}
