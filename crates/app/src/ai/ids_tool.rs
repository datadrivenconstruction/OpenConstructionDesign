// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `check_ids`: the model against a buildingSMART IDS, the project's or a named `.ids` file;
//! the Checks tab runs the same [`ddc_io::ids::check`].

use super::fmt::{self, Out};
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_io::ids::{self, Ids, Report, SpecResult};
use serde_json::{json, Value as J};

/// Failing elements listed per specification unless the call asks otherwise.
const LIMIT: usize = ddc_ai::limits::IDS_FAILS.us();

/// An IFC file larger than this is refused.
const IFC_MAX: u64 = 400 << 20;

pub const BASIS: &str = "IDS checks only that the listed information is present and well-formed \
on the elements as the IFC export names them. Passing is not proof of code compliance.";

/// The IDS to check against and where it came from.
pub fn source(c: &Core, path: Option<&str>) -> Result<(Ids, String), String> {
    match path {
        Some(p) => {
            if !p.to_ascii_lowercase().ends_with(".ids") {
                return Err("path must name a .ids file".into());
            }
            let file = super::tools_write::local_file_arg(p, c.project_file().as_deref())?;
            let (d, _) = ids::read_file(&file).map_err(|e| format!("cannot read the IDS: {}", fmt::text(&e)))?;
            let name = file.file_name().map_or_else(|| p.into(), |n| n.to_string_lossy().into());
            Ok((d, name))
        }
        None => match ids::stored(&c.ed.model)? {
            Some((name, xml)) => Ok((ids::parse(&xml)?, name)),
            None => Err("no IDS is loaded: give path, or load one on the Checks tab".into()),
        },
    }
}

/// One reason as words: `missing Pset_WallCommon.FireRating = EI30 (found: none)`.
pub fn reason_text(r: &ids::Reason) -> String {
    let found = if r.found.is_empty() { String::new() } else { format!(" (found: {})", r.found.join(", ")) };
    format!("{} {}{found}", r.code, r.facet)
}

fn spec_json(s: &SpecResult, limit: usize) -> J {
    let fails: Vec<J> = s
        .fails
        .iter()
        .take(limit)
        .map(|f| {
            json!({
                "element": format!("{}:{}", f.key.0, f.key.1),
                "name": fmt::text(&f.label),
                "reasons": f.reasons.iter().map(|r| fmt::text(&reason_text(r))).collect::<Vec<_>>(),
            })
        })
        .collect();
    let bad: std::collections::HashSet<&ddc_model::ElKey> = s.fails.iter().map(|f| &f.key).collect();
    let passing: Vec<String> =
        s.applicable.iter().filter(|k| !bad.contains(k)).take(limit).map(|k| format!("{}:{}", k.0, k.1)).collect();
    let mut o = json!({
        "name": fmt::text(&s.name),
        "ok": s.ok(),
        "cardinality": s.card.key(),
        "applies_to": fmt::text(&s.applies_to),
        "applicable": s.applicable.len(),
        "passed": s.passed(),
        "failing": s.fails.len(),
        "passing_elements": passing,
        "failures": fails,
    });
    if !s.instructions.is_empty() {
        o["instructions"] = json!(fmt::text(&s.instructions));
    }
    if !s.unknown.is_empty() {
        o["not_checked"] = json!(s.unknown);
    }
    o
}

fn reply(c: &Core, rep: &Report, source: &str, only: Option<&str>, limit: usize) -> Result<Done, String> {
    let specs: Vec<&SpecResult> = rep.specs.iter().filter(|s| only.is_none_or(|n| s.name == n)).collect();
    if specs.is_empty() {
        return Err(format!("the IDS has no specification named '{}'", fmt::text(only.unwrap_or_default())));
    }
    let list: Vec<J> = specs.iter().map(|s| spec_json(s, limit)).collect();
    let passed = specs.iter().filter(|s| s.ok()).count();
    let mut o = Out::new(c.max_chars);
    o.put("ids", &json!(fmt::text(&rep.title)));
    o.put("source", &json!(fmt::text(source)));
    o.put("elements", &json!(rep.elements));
    o.put("specs_passed", &json!(format!("{passed} of {}", specs.len())));
    o.put("basis", &json!(BASIS));
    o.list("specs", &list);
    Ok(o.finish().into())
}

/// An IFC file read from disk, entities as IDS names them (no model is opened).
fn check_file(c: &Core, ifc: &str, d: &Ids) -> Result<Report, String> {
    if !ifc.to_ascii_lowercase().ends_with(".ifc") {
        return Err("ifc must name an .ifc file".into());
    }
    let file = super::tools_write::local_file_arg(ifc, c.project_file().as_deref())?;
    let size = ddc_model::fs::metadata(&file).map_err(|e| e.to_string())?.len();
    if size > IFC_MAX {
        return Err(format!("the IFC file is larger than {} MB", IFC_MAX >> 20));
    }
    let bytes = ddc_model::fs::read(&file).map_err(|e| e.to_string())?;
    let facts = ids::ifcfacts::read(&bytes, ids::ifcfacts::Scope::Rooted)?;
    Ok(ids::check_facts(d, &facts.elems))
}

pub(super) fn check_ids(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let (d, name) = source(c, a["path"].as_str())?;
    let limit = a["limit"].as_u64().map_or(LIMIT, |n| n.min(200) as usize);
    let rep = match a["ifc"].as_str() {
        Some(p) => check_file(c, p, &d)?,
        None => ids::check(&mut c.ed.model, &d)?,
    };
    reply(c, &rep, &name, a["spec"].as_str(), limit)
}
