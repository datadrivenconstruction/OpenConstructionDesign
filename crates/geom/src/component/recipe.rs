// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Recipes of `.ddcf` 3: which works and resources one unit of a family needs. A recipe is a
//! variant of the family (a way to install it), written as flat statements:
//!
//! ```text
//! recipe "Cast iron, 2 to 4" draft pcs 1        # variant, status, unit and formula of qty_base
//! work "Cast iron, 2 to 4" cwicr:MEVO_KATO_KAKALI_KARI pcs 1
//! resource "Cast iron, 2 to 4" cwicr:labour labour h 0.6713
//! ```
//!
//! `qty_base` is the quantity of the variant per family instance, a formula over the parameters.
//! A work's `qty` is per `qty_base` unit, a resource's `qty_per_unit` per unit of its work.
//! A recipe holds no prices: they live in a separate price layer, never in the file.

use std::fmt;

/// Units a recipe may use.
pub const UNITS: &[&str] = &["pcs", "set", "m", "m2", "m3", "kg", "t", "l", "h", "kwh"];

/// Licences a built-in family may carry (SPDX ids).
pub const LICENCES: &[&str] = &["AGPL-3.0-only", "CC-BY-4.0", "CC0-1.0"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Draft,
    Checked,
}

impl Status {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "draft" => Some(Self::Draft),
            "checked" => Some(Self::Checked),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Checked => "checked",
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResKind {
    Labour,
    Material,
    Machine,
}

impl ResKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "labour" => Some(Self::Labour),
            "material" => Some(Self::Material),
            "machine" => Some(Self::Machine),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Labour => "labour",
            Self::Material => "material",
            Self::Machine => "machine",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    pub id: String,
    pub unit: String,
    pub qty: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    pub id: String,
    pub kind: ResKind,
    pub unit: String,
    pub qty_per_unit: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub variant: String,
    pub status: Status,
    /// Unit of the quantity the family gives to this variant.
    pub qty_unit: String,
    /// Formula over the family parameters (`1` for a count).
    pub qty_base: String,
    pub works: Vec<Work>,
    pub resources: Vec<Resource>,
}

pub fn unit_ok(u: &str) -> bool {
    UNITS.contains(&u)
}

/// Ids look like `source:code`; letters (any script), digits and `_ - . : /`.
pub fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= 80
        && id.chars().all(|c| c.is_alphanumeric() || "_-.:/".contains(c))
}

pub fn licence_ok(l: &str) -> bool {
    !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
}

/// `"Name" rest`: the quoted name and what follows it.
pub(super) fn quoted(s: &str) -> Result<(String, &str), String> {
    let r = s.trim_start().strip_prefix('"').ok_or("expected a quoted variant name")?;
    let (name, rest) = r.split_once('"').ok_or("unterminated variant name")?;
    if name.trim().is_empty() {
        return Err("empty variant name".into());
    }
    Ok((name.to_string(), rest.trim()))
}

fn num(s: &str, what: &str) -> Result<f64, String> {
    match s.parse::<f64>() { // num-lint: .ddcf family text is written with a point decimal
        Ok(v) if v.is_finite() && v > 0.0 => Ok(v),
        _ => Err(format!("{what} must be a number above 0, not '{s}'")),
    }
}

fn unit(s: &str) -> Result<String, String> {
    if unit_ok(s) {
        Ok(s.to_string())
    } else {
        Err(format!("unknown unit '{s}'; one of {}", UNITS.join(", ")))
    }
}

fn id(s: &str) -> Result<String, String> {
    if id_ok(s) {
        Ok(s.to_string())
    } else {
        Err(format!("bad id '{s}', expected source:code"))
    }
}

/// First word and the rest.
fn word(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    s.split_once(char::is_whitespace).map_or((s, ""), |(a, b)| (a, b.trim_start()))
}

/// `recipe "Variant" draft|checked <unit> <qty_base formula>`
pub(super) fn parse_recipe(rest: &str) -> Result<Recipe, String> {
    let (variant, r) = quoted(rest)?;
    let (st, r) = word(r);
    let (u, formula) = word(r);
    if st.is_empty() || u.is_empty() || formula.trim().is_empty() {
        return Err("recipe \"<variant>\" draft|checked <unit> <qty_base formula>".into());
    }
    let status = Status::parse(st).ok_or_else(|| format!("status must be draft or checked, not '{st}'"))?;
    Ok(Recipe {
        variant,
        status,
        qty_unit: unit(u)?,
        qty_base: formula.trim().to_string(),
        works: vec![],
        resources: vec![],
    })
}

/// `work "Variant" <id> <unit> <qty>`: variant and the work.
pub(super) fn parse_work(rest: &str) -> Result<(String, Work), String> {
    let (variant, r) = quoted(rest)?;
    let w: Vec<&str> = r.split_whitespace().collect();
    if w.len() != 3 {
        return Err("work \"<variant>\" <id> <unit> <qty>".into());
    }
    Ok((variant, Work { id: id(w[0])?, unit: unit(w[1])?, qty: num(w[2], "qty")? }))
}

/// `resource "Variant" <id> labour|material|machine <unit> <qty_per_unit>`
pub(super) fn parse_resource(rest: &str) -> Result<(String, Resource), String> {
    let (variant, r) = quoted(rest)?;
    let w: Vec<&str> = r.split_whitespace().collect();
    if w.len() != 4 {
        return Err("resource \"<variant>\" <id> labour|material|machine <unit> <qty_per_unit>".into());
    }
    let kind = ResKind::parse(w[1]).ok_or_else(|| format!("kind must be labour, material or machine, not '{}'", w[1]))?;
    Ok((variant, Resource { id: id(w[0])?, kind, unit: unit(w[2])?, qty_per_unit: num(w[3], "qty_per_unit")? }))
}

fn priced(name: &str) -> bool {
    let n = name.to_lowercase();
    n != "costunit"
        && (["cost", "price", "currency", "tariff"].iter().any(|w| n.contains(w))
            || n.split(|c: char| !c.is_alphanumeric()).any(|t| t == "eur" || t == "usd"))
}

fn money(s: &str) -> bool {
    s.contains(['€', '$', '£', '¥'])
}

/// What keeps a family out of the built-in library: licence and provenance, recipe ids and
/// units, no prices. Empty when the family is complete.
pub fn audit(f: &super::Family) -> Vec<String> {
    let mut out = vec![];
    let m = &f.meta;
    match m.license.as_deref() {
        None => out.push("no license".to_string()),
        Some(l) if !LICENCES.contains(&l) => out.push(format!("license '{l}' is not one of {}", LICENCES.join(", "))),
        _ => {}
    }
    if m.provenance.as_deref().is_none_or(|p| p.trim().is_empty()) {
        out.push("no provenance".to_string());
    }
    let class = &f.ifc.0;
    if !(class.starts_with("Ifc") && class.len() > 3 && class.bytes().all(|b| b.is_ascii_alphanumeric())) {
        out.push(format!("IFC class '{class}' is not an Ifc entity name"));
    }
    for p in &f.params {
        if priced(&p.name) {
            out.push(format!("param '{}' looks like a price; prices stay out of the file", p.name));
        }
    }
    let mut seen = std::collections::HashSet::new();
    for r in &f.recipes {
        let v = &r.variant;
        if !seen.insert(v.as_str()) {
            out.push(format!("recipe '{v}' twice"));
        }
        if !unit_ok(&r.qty_unit) {
            out.push(format!("recipe '{v}': unit '{}'", r.qty_unit));
        }
        if r.works.is_empty() {
            out.push(format!("recipe '{v}' has no work"));
        }
        for w in &r.works {
            if !id_ok(&w.id) || !unit_ok(&w.unit) || !(w.qty.is_finite() && w.qty > 0.0) {
                out.push(format!("recipe '{v}': work {} {} {}", w.id, w.unit, w.qty));
            }
        }
        for x in &r.resources {
            if !id_ok(&x.id) || !unit_ok(&x.unit) || !(x.qty_per_unit.is_finite() && x.qty_per_unit > 0.0) {
                out.push(format!("recipe '{v}': resource {} {} {}", x.id, x.unit, x.qty_per_unit));
            }
        }
        if money(v) || r.works.iter().any(|w| money(&w.id)) || r.resources.iter().any(|x| money(&x.id)) {
            out.push(format!("recipe '{v}' names a price"));
        }
    }
    out
}

/// Work ids of the recipes that `known` does not accept (`cwicr:<rate_code>` or
/// `<source>.<6 digits>`); resources are not works and stay out.
pub fn unknown_work_ids(f: &super::Family, known: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out = vec![];
    for r in &f.recipes {
        for w in r.works.iter().filter(|w| !known(&w.id)) {
            out.push(format!("recipe '{}': unknown work id {}", r.variant, w.id));
        }
    }
    out
}
