// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Chat tools over family definition texts: `family_read`, `family_validate` (reads) and
//! `family_draft` (writes only a draft for the family editor, never the model or its journal).
//! The contract and its refusals live in `ddc_ai::family_draft`; this file lends it the project.

use super::fmt::Out;
use super::plan::PlanOp;
use super::session::{Core, Done, FromWorker, Handler};
use ddc_ai::family_draft as fd;
use ddc_ai::CallCx;
use ddc_model::Model;
use serde_json::{json, Value as J};

pub const HANDLERS: [(&str, Handler); 4] = [
    ("family_reference", family_reference),
    ("family_read", family_read),
    ("family_validate", family_validate),
    ("family_draft", family_draft),
];

/// The definition text of a project family by name.
pub fn project_def(m: &Model, name: &str) -> Option<String> {
    let (id, _) = m.families().ok()?.into_iter().find(|f| f.1 == name)?;
    m.family_def(id).ok()
}

/// Visible bodies that would draw without a look, with the material they name. The rule is the
/// model's own (`Model::material_look`); every type and level of detail is built.
pub fn grey_parts(m: &Model, def: &str) -> Result<Vec<(String, String)>, String> {
    use ddc_geom::component::{Family, Lod};
    let f = Family::parse(def).map_err(|e| e.to_string())?;
    let mut sets: Vec<_> = f.types.iter().map(|t| t.values.clone()).collect();
    if sets.is_empty() {
        sets.push(vec![]);
    }
    let mut out: Vec<(String, String)> = vec![];
    for values in &sets {
        let r = f.resolve(values, &[]).map_err(|e| e.to_string())?;
        for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
            let b = f.build(&r, lod).map_err(|e| e.to_string())?;
            for p in b.parts.iter().filter(|p| p.visible && !p.void) {
                let part = (p.name.clone(), p.material.clone());
                let looked = m.material_look(&p.material).map_err(|e| e.to_string())?.is_some();
                if !looked && !out.contains(&part) {
                    out.push(part);
                }
            }
        }
    }
    Ok(out)
}

fn family_read(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let name = a["name"].as_str().ok_or("name must be text")?;
    let text = project_def(&c.ed.model, name)
        .ok_or_else(|| fd::Refusal::UnknownFamily(name.to_string()).wire())?;
    let mut o = Out::new(c.max_chars);
    o.put("name", &json!(name));
    if let Ok(f) = ddc_geom::component::Family::parse(&text) {
        let levels: Vec<J> = f
            .parts_by_level()
            .into_iter()
            .map(|(l, parts)| json!({"level": format!("{l:?}").to_lowercase(), "parts": parts}))
            .collect();
        o.put("detail_levels", &json!(levels));
        o.put("has_levels", &json!(f.has_levels()));
    }
    o.put_text("text", &text);
    Ok(o.finish().into())
}

fn family_reference(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let mut o = Out::new(c.max_chars.max(ddc_ai::family_repair::DSL_REFERENCE.len() + 200));
    o.put_own("reference", &json!(ddc_ai::family_repair::DSL_REFERENCE));
    Ok(o.finish().into())
}

fn family_validate(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let text = a["text"].as_str().ok_or("text must be text")?;
    let report = fd::check(text).map_err(|r| r.wire())?;
    let mut o = Out::new(c.max_chars);
    o.put("report", &report);
    Ok(o.finish().into())
}

/// The draft goes to the family editor by name; the project changes only on the person's load.
pub fn family_draft(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    // refusals of a text come back as the repair loop's report: excerpts, bounded rounds
    let mut book = std::mem::take(&mut c.fam_repair);
    let repair = book.state(cx.actor, web_time::Instant::now());
    let before = (repair.rounds, repair.tokens);
    // the project's precise mode decides, not the caller
    let mut a = a.clone();
    a["precise"] = json!(c.ed.model.precise_sources());
    let d = repair.draft(&a, &|n| project_def(&c.ed.model, n));
    let (rounds, tokens) = if d.is_ok() { before } else { (repair.rounds, repair.tokens) };
    c.fam_repair = book;
    let d = d?;
    if c.fam_auto_load {
        // headless apply: no person to open the editor, so the checked text is planned as a load
        let title = format!("Load family {}", d.name);
        let op = PlanOp::LoadFamily { def: d.text.clone() };
        c.add_item(title, "family draft passed the validator".into(), op, cx.actor)?;
        let mut o = Out::new(c.max_chars);
        o.put("draft_id", &json!(d.name))
            .put("status", &json!("loaded"))
            .put("in_project", &json!(true))
            .put("report", &d.report)
            .put("repair", &json!({ "rounds_used": rounds, "tokens": tokens }));
        return Ok(o.finish().into());
    }
    c.send(FromWorker::FamilyDraft {
        name: d.name.clone(),
        text: d.text.clone(),
        base_family: d.base_family.clone(),
        repair: (rounds, tokens),
        queued: c.fam_from_agent,
    });
    let mut o = Out::new(c.max_chars);
    o.put("draft_id", &json!(d.name))
        .put("status", &json!(if c.fam_from_agent { "pending_user" } else { "draft" }))
        .put("in_project", &json!(false))
        .put("report", &d.report)
        .put("repair", &json!({ "rounds_used": rounds, "tokens": tokens }));
    Ok(o.finish().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESK: &str = "family Desk
category furniture
param Width length type 1200mm
extrude Board rect(0, 0, Width, 600mm) z(0, 40mm)
";

    #[test]
    fn project_def_reads_a_loaded_family() {
        let mut m = Model::open(":memory:").unwrap();
        m.load_family(DESK).unwrap();
        assert!(project_def(&m, "Desk").unwrap().contains("family Desk"));
        assert!(project_def(&m, "Ghost").is_none());
        let r = fd::draft(&json!({ "text": DESK }), &|n| project_def(&m, n)).unwrap_err();
        assert_eq!(r.kind(), "name_taken");
        assert_eq!(r.code(), ddc_model::refusal::RefusalCode::NameTaken);
        let ok = fd::draft(&json!({ "text": DESK, "base_family": "Desk" }), &|n| project_def(&m, n));
        assert!(ok.is_ok());
    }
}

#[cfg(test)]
#[path = "fam_place_tests.rs"]
mod place_tests;
