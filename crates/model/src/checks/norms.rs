// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Norm checks: rules as data files, each with its source document and clause. The model is
//! judged by code only: the same model and pack give the same findings in the same order. AI
//! may explain a finding or draft a fix; it never decides that a rule is broken.
//!
//! The pack format is JSON: `{"rules": [{"id", "title": {"en", <locale>...}, "source": {"doc",
//! "clause"}, "example", "severity", "scope", "check"}]}`; `scope` and `check` are the same
//! shapes as company rules (`param_present`, `param_range`, `param_in`, `count`, `clearance`,
//! `unique`, `param_value`). Packs shipped here are examples to verify by an engineer.

use std::collections::BTreeMap;

use serde_json::{json, Value as J};

use super::rule_def::run_rules;
use super::{finalize, rule_from, CheckScope, Finding, RuleDef, Severity};
use crate::{ElKey, Error, Model};
use crate::{ParamSpec, ParamType};

/// Id of the country-neutral pack whose rows the norms panel shows before a pack is chosen.
pub const STARTER_PACK_ID: &str = "generic";

#[derive(Clone, Debug, PartialEq)]
pub struct NormRule {
    /// `def.title` is the English title, `def.source_text` the document and clause.
    pub def: RuleDef,
    /// Titles other than English given inline by the pack, by locale code (older or user packs);
    /// shipped packs keep translations in the UI locale bundles under [`text_key`].
    pub titles: BTreeMap<String, String>,
    pub doc: String,
    pub clause: String,
    /// Shipped as an example: an engineer verifies it before relying on it.
    pub example: bool,
}

impl NormRule {
    pub fn id(&self) -> &str {
        &self.def.id
    }
    /// English title, the source text.
    pub fn title(&self) -> &str {
        &self.def.title
    }
    /// Inline title in `lang`, if the pack gave one.
    pub fn title_in(&self, lang: &str) -> Option<&str> {
        self.titles
            .get(lang)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
    }
    /// `SP 1.13130.2020 p.4.2.5`.
    pub fn citation(&self) -> String {
        format!("{} {}", self.doc, self.clause).trim().to_string()
    }
}

/// Locale-bundle key of a rule's title: `norm_rule.<id>`.
pub fn text_key(rule_id: &str) -> String {
    format!("norm_rule.{rule_id}")
}

/// Non-English entries of a `{"en": .., "<locale>": ..}` text object.
pub(crate) fn local_texts(v: &J) -> BTreeMap<String, String> {
    v.as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "en")
        .filter_map(|(k, x)| x.as_str().map(|x| (k.clone(), x.to_string())))
        .collect()
}

fn bad<T>(what: &str) -> Result<T, Error> {
    Err(Error::Invalid(format!("norm pack: {what}")))
}

fn text(v: &J, k: &str) -> Result<String, Error> {
    match v[k].as_str() {
        Some(s) if !s.trim().is_empty() => Ok(s.to_string()),
        _ => bad(k),
    }
}

/// Reads a pack. The first bad rule refuses the whole pack; ids must be unique in it.
pub fn load_norm_pack(json: &str) -> Result<Vec<NormRule>, Error> {
    let v: J = serde_json::from_str(json)?;
    let list = v.as_array().or_else(|| v["rules"].as_array());
    let Some(list) = list else {
        return bad("expected a list of rules");
    };
    let mut out: Vec<NormRule> = Vec::with_capacity(list.len());
    for r in list {
        let title_en = text(&r["title"], "en")?;
        let titles = local_texts(&r["title"]);
        let doc = text(&r["source"], "doc")?;
        let clause = text(&r["source"], "clause")?;
        let mut flat = r.clone();
        flat["title"] = json!(title_en);
        flat["source_text"] = json!(format!("{doc} {clause}"));
        let def = rule_from(&flat)?;
        if out.iter().any(|o| o.def.id == def.id) {
            return bad("duplicate id");
        }
        out.push(NormRule {
            def,
            titles,
            doc,
            clause,
            example: r["example"].as_bool().unwrap_or(false),
        });
    }
    Ok(out)
}

/// The panel rows of the country-neutral pack; a damaged pack is an error to show, never an empty set.
pub fn starter_pack() -> Result<Vec<NormRule>, Error> {
    let pack = super::norm_pack::PackSet::embedded().resolve(STARTER_PACK_ID)?;
    Ok(pack_norm_rules(&pack))
}

/// Every rule of `pack` as a panel row: its engine rules first, as they are, then one row per
/// rule of the other kinds (formula, ratio, ...). Those rows describe the rule for the table;
/// [`run_pack_norms`] runs them through the pack checker, never through `def`.
pub fn pack_norm_rules(pack: &super::norm_pack::NormPack) -> Vec<NormRule> {
    use super::norm_pack::PackCheck;
    let mut out = pack.legacy_rules();
    for r in &pack.rules {
        if let PackCheck::Kind(_) = r.check {
            let doc = pack
                .source(&r.source)
                .map_or(r.source.clone(), |s| s.title.clone());
            out.push(NormRule {
                def: RuleDef {
                    id: r.id.clone(),
                    title: r.text("en").to_string(),
                    source_text: Some(format!("{doc} {}", r.clause)),
                    severity: r.severity,
                    scope: super::RuleScope {
                        cats: vec![],
                        levels: None,
                        type_name: None,
                        when: None,
                    },
                    // never run: the pack checker evaluates the kind
                    check: super::RuleCheck::ParamPresent {
                        param: String::new(),
                    },
                },
                titles: r
                    .text
                    .iter()
                    .filter(|(k, _)| k.as_str() != "en")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
                doc,
                clause: r.clause.clone(),
                example: r.example || !r.verified,
            });
        }
    }
    out
}

/// The fixed unit names a finding can carry.
const UNITS: [&str; 14] = [
    "m", "m2", "m3", "count", "ratio", "h", "W/m2K", "dB", "kN/m2", "C", "m3/h", "m3/h m2", "min",
    "",
];

/// Runs `rules` (from [`pack_norm_rules`] of `pack`): engine rules as [`run_norms`] does, the
/// other kinds through the pack checker for `ctx`; one list in the same order as `run_norms`.
pub fn run_pack_norms(
    m: &Model,
    pack: &super::norm_pack::NormPack,
    rules: &[NormRule],
    scope: &CheckScope,
    ctx: &super::norm_kinds::PackCtx,
) -> Result<Vec<NormFinding>, Error> {
    use super::norm_pack::PackCheck;
    let engine = pack.legacy_rules();
    let mut out = run_norms(m, &rules[..engine.len().min(rules.len())], scope)?;
    let kinds: Vec<&str> = pack
        .rules
        .iter()
        .filter(|r| matches!(r.check, PackCheck::Kind(_)))
        .map(|r| r.id.as_str())
        .collect();
    for f in super::norm_kinds::run_pack(m, pack, scope, ctx)?.findings {
        if !kinds.contains(&f.rule_id.as_str()) {
            continue;
        }
        let Some(i) = rules.iter().position(|r| r.def.id == f.rule_id) else {
            continue;
        };
        out.push(NormFinding {
            rule_id: f.rule_id,
            severity: f.severity,
            elements: f.elements,
            at: None,
            measured: f.measured,
            required: f.required,
            unit: UNITS
                .iter()
                .find(|u| **u == f.unit.as_str())
                .copied()
                .unwrap_or(""),
            rule_index: i,
            clause: None,
        });
    }
    out.sort_by(|a, b| {
        (a.severity, a.rule_index, &a.elements).cmp(&(b.severity, b.rule_index, &b.elements))
    });
    Ok(out)
}

/// One broken rule on one element (or on the whole scope when `elements` is empty).
#[derive(Clone, Debug, PartialEq)]
pub struct NormFinding {
    pub rule_id: String,
    pub severity: Severity,
    pub elements: Vec<ElKey>,
    pub at: Option<[f64; 3]>,
    /// What the model has and what the rule requires, in `unit` (`m`, `m2`, `m3`, `count`, or
    /// empty for a plain number).
    pub measured: Option<f64>,
    pub required: Option<f64>,
    pub unit: &'static str,
    /// Index of the rule in the pack that was run.
    pub rule_index: usize,
    /// The sub-clause when the rule cites a finer one per case (`p.4.4.1 b)`).
    pub clause: Option<String>,
}

impl NormFinding {
    /// The clause to cite: the case's own, else the rule's.
    pub fn clause_of<'a>(&'a self, rule: &'a NormRule) -> &'a str {
        self.clause.as_deref().unwrap_or(&rule.clause)
    }
}

fn from_finding(f: &Finding, rule_index: usize, rule: &NormRule) -> NormFinding {
    // a note ("not set", "not defined") has nothing measured
    let note = ["ai.check.rule.unset", "ai.check.rule.undefined"].contains(&f.msg_key);
    let numbers = f.measure.filter(|_| !note);
    NormFinding {
        rule_id: rule.def.id.clone(),
        severity: f.severity,
        elements: f.elements.clone(),
        at: f.at,
        measured: numbers.map(|m| m.value),
        required: numbers.map(|m| m.limit),
        unit: numbers.map_or("", |m| m.unit),
        rule_index,
        clause: f.args.iter().find(|a| a.0 == "clause").map(|a| a.1.clone()),
    }
}

/// Runs `rules` on `m`: errors first, then pack order, then element keys, so a repeat run on
/// the same model is identical.
pub fn run_norms(
    m: &Model,
    rules: &[NormRule],
    scope: &CheckScope,
) -> Result<Vec<NormFinding>, Error> {
    let mut out = vec![];
    for (i, r) in rules.iter().enumerate() {
        let mut fs: Vec<Finding> = vec![];
        run_rules(m, std::slice::from_ref(&r.def), scope, &mut fs)?;
        finalize(m, &mut fs);
        out.extend(fs.iter().map(|f| from_finding(f, i, r)));
    }
    out.sort_by(|a, b| {
        (a.severity, a.rule_index, &a.elements).cmp(&(b.severity, b.rule_index, &b.elements))
    });
    Ok(out)
}

fn priority(s: Severity) -> &'static str {
    match s {
        Severity::Error => "High",
        Severity::Warning => "Normal",
        Severity::Info => "Low",
    }
}

fn severity_name(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

/// Topics in the BCF shape (title, priority, components) with the rule, clause and numbers.
/// The topic id is derived from the rule and elements, so an export is repeatable.
pub fn findings_json(rules: &[NormRule], findings: &[NormFinding]) -> String {
    findings_json_for(rules, findings, None)
}

/// [`findings_json`] that names the project's norm pack; a partial pack says so
/// (`complete: false` and the keys it lacks), so a clean report is not read as full coverage.
pub fn findings_json_for(
    rules: &[NormRule],
    findings: &[NormFinding],
    pack: Option<&super::norm_pack::NormPack>,
) -> String {
    let topics: Vec<J> = findings
        .iter()
        .filter_map(|f| {
            let r = rules.get(f.rule_index)?;
            let els: Vec<String> = f.elements.iter().map(|(t, i)| format!("{t}:{i}")).collect();
            Some(json!({
                "id": format!("{}|{}", f.rule_id, els.join(",")),
                "title": r.def.title,
                "titles": r.titles,
                "priority": priority(f.severity),
                "severity": severity_name(f.severity),
                "rule": {
                    "id": r.def.id,
                    "document": r.doc,
                    "clause": f.clause_of(r),
                    "example": r.example,
                },
                "components": f.elements.iter()
                    .map(|(t, i)| json!({"type": t, "id": i}))
                    .collect::<Vec<_>>(),
                "measured": f.measured,
                "required": f.required,
                "unit": f.unit,
                "point": f.at,
            }))
        })
        .collect();
    let mut doc = json!({"format": "ddc-norm-findings", "version": 1, "topics": topics});
    if let Some(p) = pack {
        doc["pack"] = json!({"id": p.id, "version": p.meta["version"], "complete": p.complete(), "missing": p.missing()});
    }
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

/// Project parameters the norm rules read: (name, type, category). The names are the contract
/// between the editor's property panels and the rule packs.
pub const NORM_PARAMS: [(&str, ParamType, &str); 5] = [
    ("Purpose", ParamType::Text, "room"),
    ("Occupants", ParamType::Int, "room"),
    ("EvacuationExit", ParamType::YesNo, "door"),
    ("Accessible", ParamType::YesNo, "door"),
    ("Headroom", ParamType::Length, "stair"),
];

/// Values of `Purpose` the starter pack understands.
pub const PURPOSES: [&str; 8] = [
    "residential",
    "kitchen",
    "corridor",
    "office",
    "public",
    "service",
    "technical",
    "workplace_passage",
];

impl Model {
    /// Names of the norm parameters the project does not have yet.
    pub fn norm_params_missing(&self) -> Result<Vec<&'static str>, Error> {
        let mut out = vec![];
        for (name, _, _) in NORM_PARAMS {
            if self.param_by_name(name)?.is_none() {
                out.push(name);
            }
        }
        Ok(out)
    }

    /// Adds the missing norm parameters in one undoable step; returns how many were added.
    pub fn ensure_norm_params(&mut self) -> Result<usize, Error> {
        let specs: Vec<ParamSpec> = self
            .norm_params_missing()?
            .into_iter()
            .filter_map(|n| NORM_PARAMS.iter().find(|p| p.0 == n))
            .map(|(name, ptype, cat)| ParamSpec {
                name: (*name).to_string(),
                ptype: *ptype,
                per_type: false,
                unit: String::new(),
                group: "Norms".to_string(),
                guid: None,
                categories: vec![(*cat).to_string()],
            })
            .collect();
        if specs.is_empty() {
            return Ok(0);
        }
        Ok(self.add_params(&specs)?.len())
    }
}
