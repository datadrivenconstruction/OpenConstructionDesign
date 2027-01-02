// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `check_ids`: the model against a buildingSMART IDS, the project's or a named `.ids` file;
//! the Checks tab runs the same [`ddc_io::ids::check_steps`]. `export_ids_report` and `ids_to_issues`
//! hand its report or its issues to the person as chat cards; nothing is kept until they confirm.

use super::fmt::{self, Out};
use super::ids_out::{self, Fmt};
use super::session::{Core, Done, FromWorker, ReqOffer, AWAITING_CARD_SAVE};
use ddc_ai::CallCx;
use ddc_io::ids::{self, Ids, Report, SpecResult};
use serde_json::{json, Value as J};

/// Failing elements listed per specification unless the call asks otherwise.
const LIMIT: usize = ddc_ai::limits::IDS_FAILS.us();

/// An IFC file larger than this is refused.
const IFC_MAX: u64 = ddc_ai::limits::IDS_IFC_BYTES.n();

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
    format!("{} {}{found}", r.word(), r.facet)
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
    if !rep.unread.is_empty() {
        let lost: Vec<String> = rep.unread.iter().map(|x| fmt::text(x)).collect();
        o.put("quantities_not_checked", &json!(lost));
    }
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

/// The model of the call against `d`, its steps on the card of the call `tool`. A copy that is still
/// as the open project is shares the elements of the Checks tab's last check, both ways.
fn check_model(c: &mut Core, d: &Ids, tool: &str) -> Result<Report, String> {
    let slot = c.tools_now.clone();
    let tell = move |step: ids::Step, done: usize, total: usize| {
        if let Some(card) = super::tool_progress::current(&slot) {
            super::ui::ids::tell_call(&card, tool, step, done, total);
        }
    };
    let at = ids::State::of(&c.ed.model, &crate::project::DERIVED);
    let (kept, at) = match c.head_of_copy() {
        Some(head) => (c.ids_kept.clone(), at.map(|s| s.at_head(head))),
        None => (c.ids_draft.clone(), at),
    };
    ddc_io::sheets::finish(ids::check_steps(&mut c.ed.model, d, &kept, at, &tell))
}

/// The IDS check the call asks for: the model, or an `.ifc` file when `ifc` names one.
fn run(c: &mut Core, a: &J, tool: &str) -> Result<(Report, String), String> {
    let (d, name) = source(c, a["path"].as_str())?;
    let rep = match a["ifc"].as_str() {
        Some(p) => check_file(c, p, &d)?,
        None => check_model(c, &d, tool)?,
    };
    Ok((rep, name))
}

pub(super) fn check_ids(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let limit = a["limit"].as_u64().map_or(LIMIT, |n| n.min(200) as usize);
    let (rep, name) = run(c, a, "check_ids")?;
    reply(c, &rep, &name, a["spec"].as_str(), limit)
}

fn passed_text(rep: &Report) -> String {
    format!("{} of {}", rep.specs.iter().filter(|s| s.ok()).count(), rep.specs.len())
}

/// The report of the check offered as a file; the person picks where it goes.
pub(super) fn export_ids_report(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let f = match a["format"].as_str() {
        None => Fmt::Html,
        Some(w) => Fmt::parse(w).ok_or("format must be html, xlsx or pdf")?,
    };
    let (rep, name) = run(c, a, "export_ids_report")?;
    let passed = passed_text(&rep);
    c.send(FromWorker::Req(ReqOffer::Ids { rep: Box::new(rep), source: name.clone(), fmt: f }));
    let mut o = Out::new(c.max_chars);
    o.put("source", &json!(fmt::text(&name)));
    o.put("specs_passed", &json!(passed));
    o.put("format", &json!(f.ext()));
    o.put("status", &json!("awaiting_confirmation"));
    o.put("note", &json!(AWAITING_CARD_SAVE));
    Ok(o.finish().into())
}

/// One issue card per failing specification of the model's check; a specification that already
/// has its issue is skipped and counted.
pub(super) fn ids_to_issues(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let (d, name) = source(c, a["path"].as_str())?;
    let mut rep = check_model(c, &d, "ids_to_issues")?;
    if let Some(only) = a["spec"].as_str() {
        rep.specs.retain(|s| s.name == only);
        if rep.specs.is_empty() {
            return Err(format!("the IDS has no specification named '{}'", fmt::text(only)));
        }
    }
    let (fresh, old) = ids_out::drafts(&c.ed.model, &rep, &name, &ids_out::labels_now())?;
    let titles: Vec<String> = fresh.iter().map(|t| fmt::text(&t.title)).collect();
    for mut t in fresh {
        t.author = cx.actor.to_string();
        c.send(FromWorker::IssueDraft(Box::new(t)));
    }
    let mut o = Out::new(c.max_chars);
    o.put("source", &json!(fmt::text(&name)));
    o.put("specs_passed", &json!(passed_text(&rep)));
    o.put("drafted", &json!(titles));
    o.put("already_issues", &json!(old.len()));
    if titles.is_empty() {
        o.put("note", &json!("no failing specification without an issue: nothing to draft"));
    } else {
        o.put("status", &json!("awaiting_confirmation"));
        o.put("note", &json!(AWAITING_CARD_SAVE));
    }
    Ok(o.finish().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::session::pure_exec::PureRun;

    const IDS: &str = r#"<ids xmlns="http://standards.buildingsmart.org/IDS"><info><title>T</title></info><specifications>
<specification name="Walls need a fire rating"><applicability minOccurs="1"><entity><name><simpleValue>IFCWALL</simpleValue></name></entity></applicability>
<requirements><property><propertySet><simpleValue>Pset_WallCommon</simpleValue></propertySet><baseName><simpleValue>FireRating</simpleValue></baseName></property></requirements>
</specification></specifications></ids>"#;

    fn editor() -> crate::editor::Editor {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let m = &mut ed.model;
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m.add_wall_type("w", &[ddc_model::LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let s = ddc_model::WallSpec { a: (0.0, 0.0), b: (4.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&s).unwrap();
        ids::store(&ed.model, "client.ids", IDS).unwrap();
        ed
    }

    #[test]
    fn the_report_is_offered_not_written() {
        let ed = editor();
        let mut run = PureRun::of_editor(&ed, "export_ids_report");
        let o = run.call("export_ids_report", &json!({"format": "xlsx"}));
        assert!(!o.is_error, "{}", o.text);
        assert!(o.text.contains("awaiting_confirmation") && o.text.contains("0 of 1"), "{}", o.text);
        let offers: Vec<FromWorker> = run.sent().into_iter().filter(|m| matches!(m, FromWorker::Req(_))).collect();
        let [FromWorker::Req(ReqOffer::Ids { rep, source, fmt })] = offers.as_slice() else { panic!("one IDS offer") };
        assert_eq!((source.as_str(), *fmt, rep.specs.len()), ("client.ids", Fmt::Xlsx, 1));
        assert!(run.call("export_ids_report", &json!({"format": "docx"})).is_error);
    }

    /// The first check of the assistant leaves the elements to the Checks tab and to its own next
    /// one; a draft is checked by itself.
    #[test]
    fn the_export_is_shared_with_the_checks_tab_until_there_is_a_draft() {
        let ed = editor();
        let quantity = IDS.replace("Pset_WallCommon", "Qto_WallBaseQuantities").replace("FireRating", "Length");
        ids::store(&ed.model, "client.ids", &quantity).unwrap();
        let mut run = PureRun::of_editor(&ed, "check_ids");
        let kept = ids::Kept::default();
        run.core_mut().ids_kept = kept.clone();
        for tool in ["check_ids", "export_ids_report", "check_ids"] {
            let o = run.call(tool, &json!({}));
            assert!(!o.is_error && o.text.contains("1 of 1"), "{}", o.text);
            assert_eq!(kept.exports(), 1, "{tool}");
        }
        let d = ids::parse(&quantity).unwrap();
        let (mut m, at) = (ddc_model::Model::open(":memory:").unwrap(), ids::State::of(&ed.model, &crate::project::DERIVED));
        let rep = ddc_io::sheets::finish(ids::check_steps(&mut m, &d, &kept, at, &|_, _, _| {})).unwrap();
        assert_eq!((rep.elements, kept.exports()), (1, 1), "the tab reads what the assistant left");
        let c = run.core_mut();
        c.ed.model.add_level("L2", 3.0).unwrap();
        assert!(c.head_of_copy().is_none());
        check_model(c, &d, "check_ids").unwrap();
        assert_eq!(kept.exports(), 1, "a draft leaves the shared elements alone");
    }

    #[test]
    fn a_failing_specification_becomes_one_issue_card() {
        let ed = editor();
        let mut run = PureRun::of_editor(&ed, "ids_to_issues");
        let o = run.call("ids_to_issues", &json!({}));
        assert!(!o.is_error, "{}", o.text);
        let drafts = run.issue_drafts();
        assert_eq!(drafts.len(), 1, "{}", o.text);
        assert_eq!(drafts[0].title, "Walls need a fire rating");
        assert_eq!(drafts[0].elements.len(), 1);
        assert!(run.call("ids_to_issues", &json!({"spec": "Doors"})).is_error);
    }

    #[test]
    fn a_specification_with_its_issue_is_not_drafted_again() {
        let mut ed = editor();
        let (d, name) = (ids::parse(IDS).unwrap(), "client.ids");
        let rep = ids::check(&mut ed.model, &d).unwrap();
        let made = ids_out::make_issues(&mut ed, &rep, name, &ids::report::Labels::default(), "me").unwrap();
        assert_eq!(made.created, 1);
        let mut run = PureRun::of_editor(&ed, "ids_to_issues_again");
        let o = run.call("ids_to_issues", &json!({}));
        assert!(!o.is_error, "{}", o.text);
        assert!(run.issue_drafts().is_empty(), "{}", o.text);
        assert!(o.text.contains("nothing to draft"), "{}", o.text);
    }
}
