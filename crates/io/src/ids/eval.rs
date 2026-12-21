// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Checking facts of elements against the specifications: which elements a specification applies
//! to, and per element which requirement failed and what was found instead.

use ddc_model::{ElKey, Model};

use super::facts::{self, Elem, Fv, Kind};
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
    // num-lint: IDS values are xs:double, always dot-decimal
    s.trim().parse::<f64>().ok().filter(|x| x.is_finite())
}

fn bool_of(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | ".t." => Some(true),
        "false" | "0" | ".f." => Some(false),
        _ => None,
    }
}

/// IDS 1.0 equality of reals: within `TOL` of the wanted value, relative plus absolute.
fn close(want: f64, got: f64) -> bool {
    let tol = TOL * want.abs() + TOL;
    (want - got).abs() <= tol * (1.0 + 1e-9)
}

/// An IDS integer: digits with an optional sign, no point or exponent.
fn int_of(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() || !t.trim_start_matches(['+', '-']).bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    t.parse::<i64>().ok()
}

/// One expected word against one found value. The editor's own facts (`loose`) compare numbers
/// and booleans by meaning whatever their type; IFC facts by their type as IDS 1.0 sets it:
/// numbers within the tolerance, integers as integers, booleans as `true`/`false`, text exactly.
fn same(want: &str, got: &Fv, ci: bool, loose: bool) -> bool {
    if loose {
        if let (Some(a), Some(b)) = (num(want), num(&got.text)) {
            return close(a, b);
        }
        if want.eq_ignore_ascii_case("true") || want.eq_ignore_ascii_case("false") {
            if let (Some(a), Some(b)) = (bool_of(want), bool_of(&got.text)) {
                return a == b;
            }
        }
        return if ci { want.eq_ignore_ascii_case(&got.text) } else { want == got.text };
    }
    match got.kind {
        Kind::Object => false,
        Kind::Text => {
            if ci {
                want.eq_ignore_ascii_case(&got.text)
            } else {
                want == got.text
            }
        }
        Kind::Bool => (want == "true" || want == "false") && (want == "true") == (got.text == "true"),
        Kind::Int => int_of(want).is_some_and(|a| int_of(&got.text) == Some(a)),
        Kind::Real => matches!((num(want), num(&got.text)), (Some(a), Some(b)) if close(a, b)),
    }
}

fn restr_holds(r: &Restr, v: &Fv, ci: bool, loose: bool) -> bool {
    if v.kind == Kind::Object {
        return false;
    }
    if !r.enums.is_empty() && !r.enums.iter().any(|e| same(e, v, ci, loose)) {
        return false;
    }
    let probe = if ci { v.text.to_ascii_uppercase() } else { v.text.clone() };
    // several patterns of one restriction are alternatives; they only apply to text
    if !r.patterns.is_empty()
        && ((!loose && v.kind != Kind::Text) || !r.patterns.iter().any(|(_, re)| re.is_match(&v.text) || re.is_match(&probe)))
    {
        return false;
    }
    let bounds = [r.min_inc, r.max_inc, r.min_exc, r.max_exc];
    if bounds.iter().any(Option::is_some) {
        if !loose && !matches!(v.kind, Kind::Real | Kind::Int) {
            return false;
        }
        let Some(x) = num(&v.text) else { return false };
        // bounds are exact: only equality has a tolerance
        if r.min_inc.is_some_and(|b| x < b)
            || r.max_inc.is_some_and(|b| x > b)
            || r.min_exc.is_some_and(|b| x <= b)
            || r.max_exc.is_some_and(|b| x >= b)
        {
            return false;
        }
    }
    let n = v.text.chars().count();
    !(r.length.is_some_and(|l| n != l) || r.min_len.is_some_and(|l| n < l) || r.max_len.is_some_and(|l| n > l))
}

impl Val {
    /// A name or an untyped word of the editor's model.
    pub fn holds(&self, v: &str, ci: bool) -> bool {
        self.holds_fv(&Fv::new(v, Kind::Text), ci, true)
    }

    pub fn holds_fv(&self, v: &Fv, ci: bool, loose: bool) -> bool {
        match self {
            Val::Simple(s) => same(s, v, ci, loose),
            Val::Restr(r) => restr_holds(r, v, ci, loose),
        }
    }

    /// An IFC name or enumeration word: case-sensitive.
    pub fn holds_word(&self, v: &str) -> bool {
        self.holds_fv(&Fv::new(v, Kind::Text), false, false)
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

/// A word of the element (a name, a predefined type): case-sensitive unless the facts are the editor's.
fn word_holds(v: &Option<Val>, got: Option<&str>, loose: bool) -> bool {
    match (v, got) {
        (None, _) => true,
        (Some(v), Some(g)) => v.holds_fv(&Fv::new(g, Kind::Text), loose, loose),
        (Some(_), None) => false,
    }
}

fn val_holds(v: &Option<Val>, got: &Fv, loose: bool) -> bool {
    v.as_ref().is_none_or(|v| v.holds_fv(got, false, loose))
}

/// Lowercase letters and digits: `Uniclass 2015` and `uniclass2015` name the same system.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Systems are compared loosely: `Uniclass 2015` in an IDS finds codes kept under `Uniclass`.
fn system_holds(v: &Val, sys: &str, loose: bool) -> bool {
    if !loose {
        return v.holds_word(sys);
    }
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
            Facet::Property { set, name, value, .. } => format!("{}.{}{}", set.text(), name.text(), eq(value)),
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
    /// holds when what it has matches.
    fn probe(&self, e: &Elem) -> (bool, bool, Vec<String>) {
        let l = e.loose;
        match self {
            Facet::Entity { name, predefined } => {
                let ok = word_holds(&Some(name.clone()), Some(&e.entity), l)
                    && (word_holds(predefined, e.predefined.as_deref(), l)
                        || (predefined.is_some() && word_holds(predefined, e.predefined_raw.as_deref(), l)));
                let mut found = e.entity.clone();
                if let Some(p) = &e.predefined {
                    found = format!("{found}.{p}");
                }
                (ok, ok, vec![found])
            }
            Facet::Attribute { name, value } => {
                let got: Vec<&facts::Attr> = e.attrs.iter().filter(|a| name.holds_word(&a.name) && a.val.is_set()).collect();
                let ok = got.iter().any(|a| val_holds(value, &a.val, l));
                (!got.is_empty(), ok, got.iter().map(|a| a.val.text.clone()).collect())
            }
            Facet::Property { set, name, value, data_type } => {
                let got: Vec<&facts::Prop> = e
                    .props
                    .iter()
                    .filter(|p| set.holds_word(&p.set) && name.holds_word(&p.name) && p.vals.iter().any(Fv::is_set))
                    .collect();
                let type_ok = |p: &facts::Prop| {
                    data_type.as_ref().is_none_or(|t| p.dtype.is_empty() || p.dtype.split('|').any(|d| d.eq_ignore_ascii_case(t)))
                };
                // every set the name matches must hold such a property
                let sets: Vec<&str> = e.sets.iter().map(String::as_str).chain(e.props.iter().map(|p| p.set.as_str())).collect();
                let sets_ok = sets.iter().filter(|s| set.holds_word(s)).all(|s| got.iter().any(|p| p.set == *s));
                let ok = !got.is_empty()
                    && sets_ok
                    && got.iter().all(|p| type_ok(p) && p.vals.iter().any(|v| v.is_set() && val_holds(value, v, l)));
                (!got.is_empty(), ok, got.iter().flat_map(|p| p.vals.iter().map(|v| v.text.clone())).collect())
            }
            Facet::Classification { system, value } => {
                let got: Vec<&(String, String)> = e
                    .classes
                    .iter()
                    .filter(|(s, c)| system.as_ref().is_none_or(|v| system_holds(v, s, l)) && (!l || !c.trim().is_empty()))
                    .collect();
                let ok = got.iter().any(|(_, c)| value.as_ref().is_none_or(|v| v.holds_fv(&Fv::new(c.as_str(), Kind::Text), false, l)));
                (!got.is_empty(), ok, got.iter().map(|(s, c)| format!("{s} {c}")).collect())
            }
            Facet::Material { value } => {
                let got: Vec<&String> = e.materials.iter().filter(|m| !m.trim().is_empty()).collect();
                let ok = got.iter().any(|m| value.as_ref().is_none_or(|v| v.holds_fv(&Fv::new(m.as_str(), Kind::Text), false, l)));
                (!got.is_empty(), ok, got.into_iter().cloned().collect())
            }
            Facet::PartOf { entity, predefined, relation } => {
                let got: Vec<&facts::Part> = e
                    .parts
                    .iter()
                    .filter(|p| relation.as_ref().is_none_or(|r| r == p.relation))
                    .collect();
                let ok = got.iter().any(|p| {
                    word_holds(&Some(entity.clone()), Some(&p.entity), l) && word_holds(predefined, p.predefined.as_deref(), l)
                });
                (ok, ok, got.iter().map(|p| format!("{} {}", p.entity, p.name)).collect())
            }
        }
    }
}

/// An optional requirement is not met by something that is there but empty: an attribute set to
/// an empty string, or a classification without a system name.
fn empty_given(f: &Facet, e: &Elem) -> bool {
    match f {
        Facet::Attribute { name, value } => {
            value.is_some() && e.attrs.iter().any(|a| name.holds_word(&a.name) && a.val.kind == Kind::Text && a.val.text.is_empty())
        }
        Facet::Classification { system, .. } => system.is_some() && !e.loose && e.classes.iter().any(|(s, _)| s.is_empty()),
        _ => false,
    }
}

fn reason(f: &Facet, card: Card, e: &Elem) -> Option<Reason> {
    let (present, holds, mut found) = f.probe(e);
    found.truncate(FOUND_MAX);
    let code = match card {
        Card::Required if !present => "missing",
        Card::Required if !holds => "wrong",
        Card::Optional if present && !holds => "wrong",
        Card::Optional if !present && empty_given(f, e) => "wrong",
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
pub fn check_facts(ids: &Ids, elems: &[Elem]) -> Report {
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
