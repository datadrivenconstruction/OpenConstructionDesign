// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Chat tools over family definition texts: `family_read`, `family_validate` (reads) and
//! `family_draft` (writes only a draft for the family editor, never the model or its journal).
//! The contract and its refusals live in `ddc_ai::family_draft`; this file lends it the project.

use super::fmt::Out;
use super::session::{Core, Done, FromWorker, Handler};
use ddc_ai::family_draft as fd;
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::Model;
use serde_json::{json, Value as J};

pub const HANDLERS: [(&str, Handler); 7] = [
    ("family_find", super::fam_find::family_find),
    ("family_reference", family_reference),
    ("family_read", family_read),
    ("family_validate", family_validate),
    ("family_draft", family_draft),
    ("family_quick", super::quick_family::family_quick),
    ("family_export", family_export),
];

/// The definition text of a project family by name.
pub fn project_def(m: &Model, name: &str) -> Option<String> {
    let (id, _) = m.families().ok()?.into_iter().find(|f| f.1 == name)?;
    m.family_def(id).ok()
}

/// A project family, else a built-in library family, else a nested part, by name.
pub fn any_def(m: &Model, name: &str) -> Option<String> {
    project_def(m, name)
        .or_else(|| ddc_model::library_source(name).map(str::to_string))
        .or_else(|| ddc_geom::component::parts::source(name).map(str::to_string))
}

/// Visible bodies that would draw without a look, with the material they name. The rule is the
/// model's own (`Model::material_look`); every type and level of detail is built.
pub fn grey_parts(m: &Model, def: &str) -> Result<Vec<(String, String)>, String> {
    grey_parts_by(def, &|name| Ok(m.material_look(name).map_err(|e| e.to_string())?.is_some()))
}

/// [`grey_parts`] where only a question is at hand: has this material a look?
pub fn grey_parts_by(def: &str, look: &dyn Fn(&str) -> Result<bool, String>) -> Result<Vec<(String, String)>, String> {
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
                let looked = look(&p.material)?;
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
    let open = c.unloaded_text(name).is_some();
    let text = c
        .current_text(name)
        .or_else(|| ddc_geom::component::parts::source(name).map(str::to_string))
        .ok_or_else(|| match c.forgotten(name) {
            Some(why) => CmdError::wire(ErrorCode::NotFound, why),
            None => fd::Refusal::UnknownFamily(name.to_string()).wire(),
        })?;
    let mut o = Out::new(c.max_chars);
    o.put("name", &json!(name));
    if open {
        o.put("open_in_editor_not_loaded", &json!(true));
    }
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

/// The person confirms the 3D file on the card; the card writes it. The family and its type are
/// built here once, so a refusal comes back now and nothing is written.
fn family_export(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let name = a["name"].as_str().ok_or("name must be text")?;
    let ty = a["type"].as_str().map(str::to_string);
    let rel = a["path"].as_str().map(|p| p.trim().to_lowercase());
    let ext = match rel.as_deref().and_then(|p| p.rsplit_once('.')).map(|(_, e)| e.to_string()) {
        Some(e) if matches!(e.as_str(), "glb" | "step" | "stp") => e,
        Some(_) => return Err("path must end with .glb, .step or .stp".to_string()),
        None if rel.is_some() => return Err("path must end with .glb, .step or .stp".to_string()),
        None => (if a["format"].as_str() == Some("step") { "step" } else { "glb" }).to_string(),
    };
    let path = super::sched_tool::export_path_ext(a, &ext)?;
    let def = any_def(&c.ed.model, name).ok_or_else(|| fd::Refusal::UnknownFamily(name.to_string()).wire())?;
    ddc_io::family_export::file_bytes(&def, &ext, ty.as_deref())?;
    c.send(FromWorker::FamilyExportOffer { name: name.to_string(), ty, ext: ext.clone(), path });
    let mut o = Out::new(c.max_chars);
    o.put("status", &json!("offered"));
    o.put("format", &json!(ext));
    Ok(o.finish().into())
}

fn family_reference(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    // our own text goes whole: the budget counts it as written, with its JSON escapes
    let reference = json!(ddc_ai::family_repair::DSL_REFERENCE);
    let mut o = Out::new(c.max_chars.max(reference.to_string().chars().count() + 200));
    o.put_own("reference", &reference);
    Ok(o.finish().into())
}

fn family_validate(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let text = a["text"].as_str().ok_or("text must be text")?;
    let report = fd::check(text).map_err(|r| r.wire())?;
    let mut o = Out::new(c.max_chars);
    o.put("report", &report);
    if report["ok"] == true {
        let id = c.fam_repair.state(cx.actor, web_time::Instant::now()).passed(text);
        o.put("draft_id", &json!(id));
    } else if let Some(r) = c.fam_repair.state(cx.actor, web_time::Instant::now()).offer(text) {
        o.put("auto_repair", &r);
    }
    Ok(o.finish().into())
}

/// The sizes a draft starts with, so the answer can name those the request did not give.
pub(super) fn sizes_told(text: &str) -> J {
    const TOLD: usize = 12;
    let Ok(f) = ddc_geom::component::Family::parse(text) else { return J::Null };
    json!(super::fam_find::numbers(&f).into_iter().take(TOLD).map(|p| super::fam_find::param_row(&f, p)).collect::<Vec<_>>())
}

/// The draft goes to the family editor by name; the project changes only on the person's load.
pub fn family_draft(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    // refusals of a text come back as the repair loop's report: excerpts, bounded rounds
    let mut book = std::mem::take(&mut c.fam_repair);
    let repair = book.state(cx.actor, web_time::Instant::now());
    let mut a = match c.patch_base(a, repair.has_text(a["base_family"].as_str())) {
        Ok(a) => a,
        Err(why) => {
            c.fam_repair = book;
            return Err(why);
        }
    };
    let before = (repair.rounds, repair.tokens);
    // the project's precise mode decides, not the caller
    a["precise"] = json!(c.ed.model.precise_sources());
    let d = repair.draft(&a, &|n| project_def(&c.ed.model, n));
    let (rounds, tokens) = if d.is_ok() { before } else { (repair.rounds, repair.tokens) };
    c.fam_repair = book;
    let d = d?;
    c.keep_draft(&d.name, &d.text);
    c.send(FromWorker::FamilyDraft {
        name: d.name.clone(),
        text: d.text.clone(),
        base_family: d.base_family.clone(),
        repair: (rounds, tokens),
        queued: c.fam_from_agent,
    });
    let mut o = Out::new(c.max_chars);
    if let Some(f) = c.forgotten_drafts() {
        o.put("forgotten_drafts", &f);
    }
    o.put("draft_id", &json!(d.name))
        .put("status", &json!(if c.fam_from_agent { "pending_user" } else { "draft" }))
        .put("in_project", &json!(false))
        .put("report", &d.report)
        .put("sizes", &sizes_told(&d.text))
        .put("repair", &json!({ "rounds_used": rounds, "tokens": tokens }));
    Ok(o.finish().into())
}

#[cfg(test)]
#[path = "fam_words_tests.rs"]
mod words_tests;

#[cfg(test)]
#[path = "fam_edit_tests.rs"]
mod edit_tests;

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

    #[test]
    fn the_reference_and_a_definition_arrive_whole() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.model.load_family(DESK).unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "fam_whole_texts");
        let o = run.call("family_reference", &json!({}));
        let v: J = serde_json::from_str(&o.text).unwrap();
        assert_eq!(v["reference"].as_str(), Some(ddc_ai::family_repair::DSL_REFERENCE), "{}", o.text);
        let o = run.call("family_read", &json!({ "name": "Desk" }));
        let v: J = serde_json::from_str(&o.text).unwrap();
        let text = v["text"].as_str().expect("text");
        assert!(text.lines().count() >= 4, "{text:?}");
        assert!(ddc_geom::component::Family::parse(text).is_ok(), "{text:?}");
    }

    #[test]
    fn a_bend_that_does_not_fit_is_not_defined_or_drafted() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "fam_bend");
        let text = "family Bar\ncategory generic\nsweep P circle(0, 0, 5mm) path(0,0,0, 100mm,0,0, 100mm,100mm,0) round(500mm)\n";
        let o = run.call("family_validate", &json!({ "text": text }));
        let v: J = serde_json::from_str(&o.text).unwrap();
        assert_eq!(v["report"]["ok"], false, "{}", o.text);
        assert!(o.text.contains("largest possible is 50mm"), "{}", o.text);
        let o = run.call("family_draft", &json!({ "text": text }));
        assert!(o.is_error && o.text.contains("largest possible is 50mm"), "{}", o.text);
        let o = run.call("define_family", &json!({"title": "Bar", "family": {"name": "AiBar", "category": "generic", "host": "none",
            "forms": [{"name": "P", "sweep": {"circle": [0, 0, "5mm"]}, "path": [[0, 0, 0], ["100mm", 0, 0], ["100mm", "100mm", 0]], "bend": "500mm"}]}}));
        assert!(o.is_error && o.text.contains("largest possible is 50mm"), "{}", o.text);
    }

    #[test]
    fn a_refused_definition_says_how_the_outline_is_written() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "fam_signature");
        let mut define = |name: &str, form: J| {
            run.call("define_family", &json!({"title": name, "family": {"name": name, "category": "generic", "host": "none", "forms": [form]}}))
        };
        let o = define("AiShort", json!({"name": "Tube", "extrude": {"ring": [0, 0, "50mm"]}, "z": [0, "1m"]}));
        assert!(o.is_error && o.text.contains("ring(cx, cy, R, r)") && !o.text.contains("internal"), "{}", o.text);
        let o = define("AiSwapped", json!({"name": "Nut", "extrude": {"ngon": ["6", 0, 0, "10mm"]}, "z": [0, "5mm"]}));
        assert!(o.is_error && o.text.contains("ngon(cx, cy, across, n)") && !o.text.contains("internal"), "{}", o.text);
        // a side count is a plain number
        let o = define("AiHex", json!({"name": "Nut", "extrude": {"ngon": [0, 0, "10mm", 6]}, "z": [0, "5mm"]}));
        assert!(!o.is_error, "{}", o.text);
    }

    #[test]
    fn a_family_whose_own_rule_is_broken_is_not_defined() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "fam_rules");
        let family = |d: &str| {
            json!({"name": "Bush", "category": "generic", "host": "none", "rules": [format!("{d} < 100mm")],
                "forms": [{"name": "Plate", "extrude": {"rect": [0, 0, d, "20mm"]}, "z": [0, "1m"]}]})
        };
        let o = run.call("define_family", &json!({"title": "Too wide", "family": family("150mm")}));
        assert!(o.is_error && o.text.contains("150mm < 100mm") && !o.text.contains("internal"), "{}", o.text);
        let o = run.call("define_family", &json!({"title": "Fits", "family": family("50mm")}));
        assert!(!o.is_error, "{}", o.text);
    }

    #[test]
    fn a_saved_family_is_replaced_only_when_asked() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.model.load_family("family Peg\ncategory generic\nextrude Body circle(0, 0, 5mm) z(0, 50mm)\n").unwrap();
        ed.reload().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "fam_replace");
        let family = |replace: bool| {
            json!({"name": "Peg", "category": "generic", "host": "none", "replace": replace,
                "forms": [{"name": "Body", "extrude": {"circle": [0, 0, "8mm"]}, "z": [0, "50mm"]}]})
        };
        let o = run.call("define_family", &json!({"title": "Peg", "family": family(false)}));
        assert!(o.is_error && o.text.contains("replace"), "{}", o.text);
        let o = run.call("define_family", &json!({"title": "Peg", "family": family(true)}));
        assert!(!o.is_error, "{}", o.text);
    }

    #[test]
    fn a_void_inside_one_body_cuts_only_that_body() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "fam_inside");
        let o = run.call("define_family", &json!({"title": "Nut", "family": {"name": "Nut on rod", "category": "generic", "host": "none",
            "forms": [{"name": "Rod", "extrude": {"circle": [0, 0, "5mm"]}, "z": [0, "100mm"]},
                {"name": "Nut", "extrude": {"circle": [0, 0, "10mm"]}, "z": ["40mm", "60mm"]},
                {"name": "Bore", "void": true, "inside": "Nut", "extrude": {"circle": [0, 0, "6mm"]}, "z": ["40mm", "60mm"]}]}}));
        assert!(!o.is_error && o.text.contains("cuts Nut only"), "{}", o.text);
    }

    /// The chat's own path: a refusal longer than one clipped message keeps the repair whole.
    #[test]
    fn a_long_draft_refusal_reaches_the_chat_whole() {
        let mut text = String::from("family Desk\ncategory furniture\nparam Height length type 740mm\n");
        for i in 0..8 {
            text.push_str(&format!(
                "extrude Leg{i} rect(InsetFromLeftEdge{i}, InsetFromFrontEdge{i}, InsetFromLeftEdge{i} + 50mm, InsetFromFrontEdge{i} + 50mm) z(0, Height - 40mm) mat(\"Oak, natural oiled finish, brushed matt, grade A\")\n"
            ));
        }
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "fam_long_refusal");
        let o = run.call("family_draft", &json!({ "text": text }));
        assert!(o.is_error, "{}", o.text);
        assert!(o.text.len() <= ddc_ai::limits::ERROR_REPLY.us(), "{} bytes", o.text.len());
        let v: J = serde_json::from_str(&o.text).unwrap();
        let detail = v["refused"]["detail"].as_str().expect("detail");
        assert!(detail.chars().count() > ddc_ai::limits::ERROR_CLIP.us(), "too short to prove anything: {detail}");
        let d: J = serde_json::from_str(detail).expect("the detail is whole JSON");
        assert!(d["note"].as_str().is_some_and(|n| n.contains("patch") && !n.contains("chars cut")), "{d}");
        assert_eq!(d["repair"]["round"], 1, "{d}");
        let msg = d["findings"][0]["msg"].as_str().expect("a finding");
        assert!(!v["error"].as_str().unwrap().contains(msg) && !v["reason"].as_str().unwrap().contains(msg), "said once: {v}");
    }
}

#[cfg(test)]
#[path = "fam_place_tests.rs"]
mod place_tests;
