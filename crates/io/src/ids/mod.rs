// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! buildingSMART Information Delivery Specification (IDS 1.0): reading a `.ids` file and checking
//! the model against it. Facets: entity, attribute, property, classification, material, partOf;
//! values as a simple value or an `xs:restriction` (enumeration, pattern, bounds, length). The
//! model is seen as its IFC export names it (see [`facts`]). The checks panel, the assistant's
//! `check_ids` and `ddc tool check_ids` all go through [`check`].

mod eval;
pub mod facts;
pub mod ifcfacts;
pub mod issues;
pub mod report;
mod write;
pub use write::to_xml;

use std::path::Path;

use regex::Regex;
use roxmltree::{Document, Node};

pub use eval::{check, check_facts, check_steps, Fail, Kept, Reason, Report, SpecResult, State, Step};

/// Where the project's IDS is kept (name and text), so a later check needs no file.
pub const KEY: &str = "checks.ids";
/// A larger file is refused: an IDS is a list of specifications, not a model.
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Specifications read from one file at most.
pub const MAX_SPECS: usize = 5000;

/// A value as IDS gives it.
#[derive(Clone, Debug)]
pub enum Val {
    Simple(String),
    Restr(Restr),
}

/// `xs:restriction`: every given part must hold; enumeration is any-of.
#[derive(Clone, Debug, Default)]
pub struct Restr {
    pub enums: Vec<String>,
    pub patterns: Vec<(String, Regex)>,
    pub min_inc: Option<f64>,
    pub max_inc: Option<f64>,
    pub min_exc: Option<f64>,
    pub max_exc: Option<f64>,
    pub length: Option<usize>,
    pub min_len: Option<usize>,
    pub max_len: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    Required,
    Optional,
    Prohibited,
}

impl Card {
    pub fn key(self) -> &'static str {
        match self {
            Card::Required => "required",
            Card::Optional => "optional",
            Card::Prohibited => "prohibited",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Facet {
    Entity { name: Val, predefined: Option<Val> },
    Attribute { name: Val, value: Option<Val> },
    Property { set: Val, name: Val, value: Option<Val>, data_type: Option<String> },
    Classification { system: Option<Val>, value: Option<Val> },
    Material { value: Option<Val> },
    PartOf { entity: Val, predefined: Option<Val>, relation: Option<String> },
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub ifc_version: String,
    /// From the applicability's `minOccurs`/`maxOccurs`: must the model have such elements.
    pub card: Card,
    pub applicability: Vec<Facet>,
    pub requirements: Vec<(Facet, Card)>,
    /// Facets this reader does not know; the spec is reported as not fully checked.
    pub unknown: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Ids {
    pub title: String,
    pub specs: Vec<Spec>,
}

impl Val {
    /// Whether a set name asked for like this can be one of quantities.
    fn names_quantities(&self) -> bool {
        let named = |s: &String| {
            let s = s.to_ascii_lowercase();
            s.starts_with("qto_") || s.contains("quantit")
        };
        match self {
            Val::Simple(s) => named(s),
            Val::Restr(r) if r.enums.is_empty() => {
                let common = |p: &(String, Regex)| p.0.starts_with("Pset_") && !p.0.contains('|');
                r.patterns.is_empty() || !r.patterns.iter().all(common)
            }
            Val::Restr(r) => r.enums.iter().any(named),
        }
    }
}

impl Ids {
    /// Whether a facet can name a quantity: only then is the export needed to check a model.
    pub fn asks_quantities(&self) -> bool {
        let asks = |f: &Facet| matches!(f, Facet::Property { set, .. } if set.names_quantities());
        self.specs.iter().any(|s| s.applicability.iter().chain(s.requirements.iter().map(|r| &r.0)).any(asks))
    }
}

fn local<'a>(n: &Node<'a, '_>) -> &'a str {
    n.tag_name().name()
}

fn kids<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| c.is_element() && local(c) == name)
}

fn kid<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> Option<Node<'a, 'i>> {
    kids(n, name).next()
}

fn text_of(n: Option<Node>) -> String {
    n.and_then(|n| n.text()).map(|t| t.trim().to_string()).unwrap_or_default()
}

fn at(n: Node, line: &str) -> String {
    let pos = n.document().text_pos_at(n.range().start);
    format!("line {}: {line}", pos.row)
}

fn num(n: Node) -> Result<f64, String> {
    let v = n.attribute("value").unwrap_or_default().trim();
    // num-lint: IDS values are xs:double, always dot-decimal
    v.parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(|| at(n, &format!("'{v}' is not a number")))
}

fn len(n: Node) -> Result<usize, String> {
    let v = n.attribute("value").unwrap_or_default().trim();
    v.parse::<usize>().map_err(|_| at(n, &format!("'{v}' is not a length")))
}

/// XSD patterns match the whole value.
fn pattern(n: Node) -> Result<(String, Regex), String> {
    let p = n.attribute("value").unwrap_or_default();
    let re = regex::RegexBuilder::new(&format!("^(?:{p})$"))
        .size_limit(1 << 20)
        .build()
        .map_err(|e| at(n, &format!("pattern '{p}': {e}")))?;
    Ok((p.to_string(), re))
}

fn value(n: Option<Node>) -> Result<Option<Val>, String> {
    let Some(n) = n else { return Ok(None) };
    if let Some(s) = kid(n, "simpleValue") {
        return Ok(Some(Val::Simple(s.text().unwrap_or_default().trim().to_string())));
    }
    let Some(r) = kid(n, "restriction") else {
        return Err(at(n, &format!("<{}> has neither simpleValue nor restriction", local(&n))));
    };
    let mut o = Restr::default();
    for c in r.children().filter(|c| c.is_element()) {
        match local(&c) {
            "enumeration" => o.enums.push(c.attribute("value").unwrap_or_default().to_string()),
            "pattern" => o.patterns.push(pattern(c)?),
            "minInclusive" => o.min_inc = Some(num(c)?),
            "maxInclusive" => o.max_inc = Some(num(c)?),
            "minExclusive" => o.min_exc = Some(num(c)?),
            "maxExclusive" => o.max_exc = Some(num(c)?),
            "length" => o.length = Some(len(c)?),
            "minLength" => o.min_len = Some(len(c)?),
            "maxLength" => o.max_len = Some(len(c)?),
            other => return Err(at(c, &format!("restriction <{other}> is not part of IDS 1.0"))),
        }
    }
    Ok(Some(Val::Restr(o)))
}

fn need(n: Node, v: Option<Val>, what: &str) -> Result<Val, String> {
    v.ok_or_else(|| at(n, &format!("<{}> needs <{what}>", local(&n))))
}

fn card_of(n: Node) -> Result<Card, String> {
    match n.attribute("cardinality").unwrap_or("required") {
        "required" => Ok(Card::Required),
        "optional" => Ok(Card::Optional),
        "prohibited" => Ok(Card::Prohibited),
        o => Err(at(n, &format!("cardinality '{o}'"))),
    }
}

/// `None`: not a facet this reader knows.
fn facet(n: Node) -> Result<Option<Facet>, String> {
    Ok(Some(match local(&n) {
        "entity" => Facet::Entity {
            name: need(n, value(kid(n, "name"))?, "name")?,
            predefined: value(kid(n, "predefinedType"))?,
        },
        "attribute" => Facet::Attribute {
            name: need(n, value(kid(n, "name"))?, "name")?,
            value: value(kid(n, "value"))?,
        },
        "property" => Facet::Property {
            set: need(n, value(kid(n, "propertySet"))?, "propertySet")?,
            name: need(n, value(kid(n, "baseName"))?, "baseName")?,
            value: value(kid(n, "value"))?,
            data_type: n.attribute("dataType").map(|t| t.trim().to_ascii_uppercase()).filter(|t| !t.is_empty()),
        },
        "classification" => Facet::Classification {
            system: value(kid(n, "system"))?,
            value: value(kid(n, "value"))?,
        },
        "material" => Facet::Material { value: value(kid(n, "value"))? },
        "partOf" => {
            let e = kid(n, "entity").ok_or_else(|| at(n, "<partOf> needs <entity>"))?;
            Facet::PartOf {
                entity: need(e, value(kid(e, "name"))?, "name")?,
                predefined: value(kid(e, "predefinedType"))?,
                relation: n.attribute("relation").map(|r| r.trim().to_ascii_uppercase()),
            }
        }
        _ => return Ok(None),
    }))
}

/// Applicability `minOccurs`/`maxOccurs` (IDS 1.0) or the same on the specification (IDS 0.9).
fn spec_card(spec: Node, app: Option<Node>) -> Card {
    let get = |k: &str| app.and_then(|a| a.attribute(k)).or_else(|| spec.attribute(k)).map(str::trim);
    if get("maxOccurs") == Some("0") {
        return Card::Prohibited;
    }
    // IDS 1.0: an applicability without minOccurs needs at least one element
    match get("minOccurs").and_then(|v| v.parse::<u64>().ok()) {
        Some(0) => Card::Optional,
        _ => Card::Required,
    }
}

/// An IFC file (STEP text) against the specifications, with every entity as an element.
pub fn check_ifc(ids: &Ids, ifc: &[u8]) -> Result<Report, String> {
    let facts = ifcfacts::read(ifc, ifcfacts::Scope::All)?;
    Ok(check_facts(ids, &facts.elems))
}

/// Reads IDS XML text; every refusal names its line.
pub fn parse(xml: &str) -> Result<Ids, String> {
    if xml.len() > MAX_BYTES {
        return Err(format!("the file is larger than {} MB", MAX_BYTES >> 20));
    }
    if !crate::xml_depth::within(xml, 64) {
        return Err("the file nests its elements deeper than 64 levels".into());
    }
    let opt = roxmltree::ParsingOptions { allow_dtd: false, ..Default::default() };
    let doc = Document::parse_with_options(xml, opt).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    if local(&root) != "ids" {
        return Err(format!("<{}> is not an IDS document (expected <ids>)", local(&root)));
    }
    let title = text_of(kid(root, "info").and_then(|i| kid(i, "title")));
    let mut specs = vec![];
    for s in kid(root, "specifications").into_iter().flat_map(|n| kids(n, "specification")) {
        if specs.len() == MAX_SPECS {
            return Err(format!("more than {MAX_SPECS} specifications"));
        }
        let app = kid(s, "applicability");
        let mut sp = Spec {
            name: s.attribute("name").unwrap_or_default().trim().to_string(),
            description: s.attribute("description").unwrap_or_default().trim().to_string(),
            instructions: s.attribute("instructions").unwrap_or_default().trim().to_string(),
            ifc_version: s.attribute("ifcVersion").unwrap_or_default().trim().to_string(),
            card: spec_card(s, app),
            applicability: vec![],
            requirements: vec![],
            unknown: vec![],
        };
        for f in app.into_iter().flat_map(|a| a.children().filter(|c| c.is_element())) {
            match facet(f)? {
                Some(x) => sp.applicability.push(x),
                None => sp.unknown.push(local(&f).to_string()),
            }
        }
        if sp.applicability.is_empty() {
            return Err(at(s, &format!("specification '{}' has no applicability facet", sp.name)));
        }
        for f in kid(s, "requirements").into_iter().flat_map(|r| r.children().filter(|c| c.is_element())) {
            match facet(f)? {
                Some(x) => sp.requirements.push((x, card_of(f)?)),
                None => sp.unknown.push(local(&f).to_string()),
            }
        }
        specs.push(sp);
    }
    if specs.is_empty() {
        return Err("the IDS has no specification".into());
    }
    Ok(Ids { title, specs })
}

/// Reads a `.ids` file: the parsed specifications and the text to keep with the project.
pub fn read_file(path: &Path) -> Result<(Ids, String), String> {
    let size = ddc_model::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES as u64 {
        return Err(format!("the file is larger than {} MB", MAX_BYTES >> 20));
    }
    let xml = ddc_model::fs::read_to_string(path).map_err(|e| e.to_string())?;
    Ok((parse(&xml)?, xml))
}

/// Keeps the IDS with the project (replacing an earlier one); refused unless it parses.
pub fn store(m: &ddc_model::Model, name: &str, xml: &str) -> Result<Ids, String> {
    let ids = parse(xml)?;
    let text = serde_json::json!({ "name": name, "xml": xml }).to_string();
    m.set_ai_policy(KEY, &text).map_err(|e| e.to_string())?;
    Ok(ids)
}

/// The project's IDS: file name and text, `None` when none was loaded.
pub fn stored(m: &ddc_model::Model) -> Result<Option<(String, String)>, String> {
    let Some(t) = m.ai_policy(KEY).map_err(|e| e.to_string())? else { return Ok(None) };
    let j: serde_json::Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
    let name = j["name"].as_str().unwrap_or_default().to_string();
    Ok(j["xml"].as_str().map(|x| (name, x.to_string())))
}

#[cfg(test)]
mod conformance;
#[cfg(test)]
mod ifc_tests;
#[cfg(test)]
mod qto_tests;
#[cfg(test)]
mod tests;
