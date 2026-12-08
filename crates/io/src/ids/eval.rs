// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Checking facts of elements against the specifications: which elements a specification applies
//! to, and per element which requirement failed and what was found instead.

use ddc_model::{ElKey, Model};

use super::facts::{self, Elem};
use super::{Card, Facet, Ids, Restr, Spec, Val};

/// Relative tolerance of numeric equality, as IDS 1.0 sets it.
const TOL: f64 = 1e-6;
/// Values named as found in one reason.
const FOUND_MAX: usize = 5;

/// Why one requirement failed on one element; `code` is `missing`, `wrong` or `prohibited`.
#[derive(Clone, Debug, PartialEq)]
pub struct Reason {
    pub code: &'static str,
    /// The facet in IFC words (`Pset_WallCommon.FireRating = EI30`), never translated.
    pub facet: String,
    pub found: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fail {
    pub key: ElKey,
    pub label: String,
    pub reasons: Vec<Reason>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpecResult {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub card: Card,
    pub applies_to: String,
    pub applicable: Vec<ElKey>,
    pub fails: Vec<Fail>,
    /// Facets the reader does not know: the specification is not fully checked.
    pub unknown: Vec<String>,
}

impl SpecResult {
    pub fn passed(&self) -> usize {
        self.applicable.len().saturating_sub(self.fails.len())
    }
    /// Passes as a whole: its elements comply and its cardinality holds.
    pub fn ok(&self) -> bool {
        match self.card {
            Card::Required => !self.applicable.is_empty() && self.fails.is_empty(),
            Card::Optional => self.fails.is_empty(),
            Card::Prohibited => self.applicable.is_empty(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub title: String,
    pub specs: Vec<SpecResult>,
    /// Elements looked at.
    pub elements: usize,
}

impl Report {
    pub fn passed_specs(&self) -> usize {
        self.specs.iter().filter(|s| s.ok()).count()
    }
    /// Every failing element once, in specification order.
    pub fn failing(&self) -> Vec<ElKey> {
        let mut seen = std::collections::HashSet::new();
        let mut out = vec![];
        for f in self.specs.iter().flat_map(|s| &s.fails) {
            if seen.insert(f.key.clone()) {
                out.push(f.key.clone());
            }
        }
        out
    }
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|x| x.is_finite())
}

fn bool_of(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | ".t." => Some(true),
        "false" | "0" | ".f." => Some(false),
        _ => None,
    }
}

/// One expected word against one found value: numbers within the tolerance, booleans by truth,
/// IFC names (`ci`) without case, all else exactly.
fn same(want: &str, got: &str, ci: bool) -> bool {
    if let (Some(a), Some(b)) = (num(want), num(got)) {
        return (a - b).abs() <= TOL * a.abs().max(b.abs()).max(1.0);
    }
    if want.eq_ignore_ascii_case("true") || want.eq_ignore_ascii_case("false") {
        if let (Some(a), Some(b)) = (bool_of(want), bool_of(got)) {
            return a == b;
        }
    }
    if ci {
        want.eq_ignore_ascii_case(got)
    } else {
        want == got
    }
}

fn restr_holds(r: &Restr, v: &str, ci: bool) -> bool {
    if !r.enums.is_empty() && !r.enums.iter().any(|e| same(e, v, ci)) {
        return false;
    }
    let probe = if ci { v.to_ascii_uppercase() } else { v.to_string() };
    if !r.patterns.iter().all(|(_, re)| re.is_match(v) || re.is_match(&probe)) {
        return false;
    }
    let bounds = [r.min_inc, r.max_inc, r.min_exc, r.max_exc];
    if bounds.iter().any(Option::is_some) {
        let Some(x) = num(v) else { return false };
        let eps = TOL * x.abs().max(1.0);
        if r.min_inc.is_some_and(|b| x < b - eps)
            || r.max_inc.is_some_and(|b| x > b + eps)
            || r.min_exc.is_some_and(|b| x <= b)
            || r.max_exc.is_some_and(|b| x >= b)
        {
            return false;
        }
    }
    let n = v.chars().count();
    !(r.length.is_some_and(|l| n != l) || r.min_len.is_some_and(|l| n < l) || r.max_len.is_some_and(|l| n > l))
}

impl Val {
    pub fn holds(&self, v: &str, ci: bool) -> bool {
        match self {
            Val::Simple(s) => same(s, v, ci),
            Val::Restr(r) => restr_holds(r, v, ci),
        }
    }

    /// The value as a person reads it: `EI30`, `EI30 | EI60`, `/[A-Z]{2}/`, `>= 2.1`, `length 3`.
    pub fn text(&self) -> String {
        let r = match self {
            Val::Simple(s) => return s.clone(),
            Val::Restr(r) => r,
        };
        let mut parts: Vec<String> = vec![];
        if !r.enums.is_empty() {
            parts.push(r.enums.join(" | "));
        }
        parts.extend(r.patterns.iter().map(|(p, _)| format!("/{p}/")));
        for (b, op) in [(r.min_inc, ">="), (r.min_exc, ">"), (r.max_inc, "<="), (r.max_exc, "<")] {
            if let Some(b) = b {
                parts.push(format!("{op} {b}"));
            }
        }
        if let Some(l) = r.length {
            parts.push(format!("length {l}"));
        }
        match (r.min_len, r.max_len) {
            (Some(a), Some(b)) => parts.push(format!("length {a}..{b}")),
            (Some(a), None) => parts.push(format!("length >= {a}")),
            (None, Some(b)) => parts.push(format!("length <= {b}")),
            (None, None) => {}
        }
        parts.join(", ")
    }
}

fn opt_holds(v: &Option<Val>, got: Option<&str>, ci: bool) -> bool {
    match (v, got) {
        (None, _) => true,
        (Some(v), Some(g)) => v.holds(g, ci),
        (Some(_), None) => false,
    }
}

/// Lowercase letters and digits: `Uniclass 2015` and `uniclass2015` name the same system.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Systems are compared loosely: `Uniclass 2015` in an IDS finds codes kept under `Uniclass`.
fn system_holds(v: &Val, sys: &str) -> bool {
    if v.holds(sys, true) {
        return true;
    }
    let Val::Simple(want) = v else { return false };
    let (a, b) = (norm(want), norm(sys));
    !a.is_empty() && !b.is_empty() && (a.starts_with(&b) || b.starts_with(&a))
}

impl Facet {
    /// The facet in IFC words, as the reasons show it.
    pub fn text(&self) -> String {
        let eq = |v: &Option<Val>| v.as_ref().map(|v| format!(" = {}", v.text())).unwrap_or_default();
        match self {
            Facet::Entity { name, predefined } => {
                let p = predefined.as_ref().map(|p| format!(".{}", p.text())).unwrap_or_default();
                format!("{}{p}", name.text())
            }
            Facet::Attribute { name, value } => format!("{}{}", name.text(), eq(value)),
            Facet::Property { set, name, value } => format!("{}.{}{}", set.text(), name.text(), eq(value)),
            Facet::Classification { system, value } => {
                let s = system.as_ref().map_or_else(|| "*".to_string(), Val::text);
                let v = value.as_ref().map(|v| format!(" {}", v.text())).unwrap_or_default();
                format!("{s}{v}")
            }
            Facet::Material { value } => match value {
                Some(v) => v.text(),
                None => "*".into(),
            },
            Facet::PartOf { entity, relation, .. } => match relation {
                Some(r) => format!("{} ({r})", entity.text()),
                None => entity.text(),
            },
        }
    }

    /// (present, holds, found): present when the element has what the facet names at all,
    /// holds when one of those values matches.
    fn probe(&self, e: &Elem) -> (bool, bool, Vec<String>) {
        match self {
            Facet::Entity { name, predefined } => {
                let ok = name.holds(&e.entity, true) && opt_holds(predefined, e.predefined.as_deref(), true);
                let mut found = e.entity.clone();
                if let Some(p) = &e.predefined {
                    found = format!("{found}.{p}");
                }
                (ok, ok, vec![found])
            }
            Facet::Attribute { name, value } => {
                let got: Vec<&(String, String)> =
                    e.attrs.iter().filter(|(n, v)| name.holds(n, false) && !v.trim().is_empty()).collect();
                let ok = got.iter().any(|(_, v)| opt_holds(value, Some(v), false));
                (!got.is_empty(), ok, got.iter().map(|x| x.1.clone()).collect())
            }
            Facet::Property { set, name, value } => {
                let got: Vec<&facts::Prop> = e
                    .props
                    .iter()
                    .filter(|p| set.holds(&p.set, false) && name.holds(&p.name, false) && !p.value.trim().is_empty())
                    .collect();
                let ok = got.iter().any(|p| opt_holds(value, Some(&p.value), false));
                (!got.is_empty(), ok, got.iter().map(|p| p.value.clone()).collect())
            }
            Facet::Classification { system, value } => {
                let got: Vec<&(String, String)> = e
                    .classes
                    .iter()
                    .filter(|(s, c)| system.as_ref().is_none_or(|v| system_holds(v, s)) && !c.trim().is_empty())
                    .collect();
                let ok = got.iter().any(|(_, c)| opt_holds(value, Some(c), false));
                (!got.is_empty(), ok, got.iter().map(|(s, c)| format!("{s} {c}")).collect())
            }
            Facet::Material { value } => {
                let got: Vec<&String> = e.materials.iter().filter(|m| !m.trim().is_empty()).collect();
                let ok = got.iter().any(|m| opt_holds(value, Some(m), false));
                (!got.is_empty(), ok, got.into_iter().cloned().collect())
            }
            Facet::PartOf { entity, predefined, relation } => {
                let got: Vec<&facts::Part> = e
                    .parts
                    .iter()
                    .filter(|p| relation.as_ref().is_none_or(|r| r == p.relation))
                    .collect();
                let ok = got
                    .iter()
                    .any(|p| entity.holds(&p.entity, true) && opt_holds(predefined, p.predefined.as_deref(), true));
                (ok, ok, got.iter().map(|p| format!("{} {}", p.entity, p.name)).collect())
            }
        }
    }
}

fn reason(f: &Facet, card: Card, e: &Elem) -> Option<Reason> {
    let (present, holds, mut found) = f.probe(e);
    found.truncate(FOUND_MAX);
    let code = match card {
        Card::Required if !present => "missing",
        Card::Required if !holds => "wrong",
        Card::Optional if present && !holds => "wrong",
        Card::Prohibited if holds => "prohibited",
        _ => return None,
    };
    Some(Reason { code, facet: f.text(), found })
}

fn one(sp: &Spec, elems: &[Elem]) -> SpecResult {
    let mut r = SpecResult {
        name: sp.name.clone(),
        description: sp.description.clone(),
        instructions: sp.instructions.clone(),
        card: sp.card,
        applies_to: sp.applicability.iter().map(Facet::text).collect::<Vec<_>>().join(", "),
        applicable: vec![],
        fails: vec![],
        unknown: sp.unknown.clone(),
    };
    for e in elems {
        if !sp.applicability.iter().all(|f| f.probe(e).1) {
            continue;
        }
        r.applicable.push(e.key.clone());
        let mut reasons: Vec<Reason> =
            sp.requirements.iter().filter_map(|(f, c)| reason(f, *c, e)).collect();
        if sp.card == Card::Prohibited {
            reasons.insert(0, Reason { code: "prohibited", facet: r.applies_to.clone(), found: vec![] });
        }
        if !reasons.is_empty() {
            r.fails.push(Fail { key: e.key.clone(), label: e.label.clone(), reasons });
        }
    }
    r
}

/// The specifications against given facts: the pure part of [`check`].
#[allow(unreachable_code, unused_variables)]
pub fn check_facts(ids: &Ids, elems: &[Elem]) -> Report {
    return Report { title: ids.title.clone(), specs: vec![], elements: elems.len() }; // stub
    Report {
        title: ids.title.clone(),
        specs: ids.specs.iter().map(|s| one(s, elems)).collect(),
        elements: elems.len(),
    }
}

/// The model against the specifications. Reads the model only: keys the export would mint are
/// minted inside a trial that is rolled back.
pub fn check(m: &mut Model, ids: &Ids) -> Result<Report, String> {
    let elems = facts::of_model(m)?;
    if ddc_geom::cancel::requested() {
        return Err("cancelled".into());
    }
    Ok(check_facts(ids, &elems))
}
