// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `merge_copy`: a colleague's copy of the project merged into this one. The tool previews the
//! merge (what is added, changed, deleted, and every conflict with both values) and opens the
//! merge window with its picks set; the person applies it there, as one undo step.

use std::collections::HashMap;

use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::merge::{prepare_merge, MergeError};
use ddc_model::source::{show, Pick};
use serde_json::{json, Value as J};

use super::fmt::{self, Out};
use super::session::{Core, Done, FromWorker};

/// Conflicts listed in the answer; the rest are counted.
const LISTED: usize = 40;

fn pick_arg(v: &J, what: &str) -> Result<Pick, String> {
    match v.as_str() {
        Some("mine") => Ok(Pick::Mine),
        Some("theirs") => Ok(Pick::Theirs),
        _ => Err(format!("{what} is mine or theirs")),
    }
}

/// `table:ID` of an element of this model.
fn element_arg(r: &str) -> Option<(String, i64)> {
    let (t, id) = r.split_once(':')?;
    Some((t.to_string(), id.parse().ok()?))
}

pub fn merge_copy(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let p = a["path"].as_str().ok_or("path must name a .ddc project file")?;
    if !p.to_ascii_lowercase().ends_with(".ddc") {
        return Err("path must name a .ddc project file".into());
    }
    let path = super::tools_write::local_file_arg(p, c.project_file().as_deref())?;
    let all = match &a["pick"] {
        J::Null => None,
        v => Some(pick_arg(v, "pick")?),
    };
    let line = c.ed.model.merge_lineage().map_err(|e| e.to_string())?;
    let prepared = prepare_merge(&line, &path, &crate::collab::work_dir("ai-merge")).map_err(|e| match e {
        MergeError::NoCommonBase => {
            "another project: no shared history and no element key (GlobalId) in common".to_string()
        }
        e => e.to_string(),
    })?;
    let plan = c.ed.model.merge_preview(&prepared).map_err(|e| e.to_string())?;
    let mut each = HashMap::new();
    for x in a["picks"].as_array().into_iter().flatten() {
        let r = x["element"].as_str().unwrap_or_default();
        let k = element_arg(r).ok_or_else(|| format!("{}: give an element as table:ID", fmt::text(r)))?;
        if !plan.conflicts.iter().any(|cf| cf.table == k.0 && cf.id == k.1) {
            return Err(CmdError::wire(ErrorCode::NotFound, format!("{r} is not a conflict of this merge")));
        }
        each.insert(k, pick_arg(&x["pick"], "each pick")?);
    }
    let value = |v: &J| match v {
        J::String(s) => json!(fmt::text(s)),
        v => json!(fmt::text(&show(v))),
    };
    let listed: Vec<J> = plan
        .conflicts
        .iter()
        .take(LISTED)
        .map(|cf| {
            let fields: Vec<J> = cf
                .fields
                .iter()
                .map(|f| json!({"field": f.field, "mine": value(&f.mine), "theirs": value(&f.theirs)}))
                .collect();
            let k = (cf.table.clone(), cf.id);
            let pick = each.get(&k).copied().or(all).map_or("mine", |p| match p {
                Pick::Theirs => "theirs",
                _ => "mine",
            });
            json!({"element": format!("{}:{}", cf.table, cf.id), "case": cf.case.key(), "fields": fields, "pick": pick})
        })
        .collect();
    c.audit_as(cx.actor, "tool_write", Some(format!("merge {}", fmt::text(p))), None, "ok");
    let mut o = Out::new(c.max_chars);
    o.put("added", &json!(plan.added));
    o.put("changed", &json!(plan.changed));
    o.put("deleted", &json!(plan.deleted));
    o.put("conflicts", &json!(plan.conflicts.len()));
    if prepared.by_key {
        o.put("matched_by", &json!("global_id"));
        o.put("note", &json!("No common history: elements are matched by GlobalId and deletions are not detected."));
    }
    o.list("conflict_list", &listed);
    if plan.conflicts.len() > LISTED {
        o.put("more_conflicts", &json!(plan.conflicts.len() - LISTED));
    }
    if plan.nothing {
        o.put("status", &json!("no_effect"));
        return Ok(o.finish().into());
    }
    c.send(FromWorker::Merge(crate::collab::MergeOffer { model: None, path, all, each }));
    o.put("status", &json!("awaiting_confirmation"));
    o.put("next", &json!("The merge window shows it with these picks; the person applies it as one undo step."));
    Ok(o.finish().into())
}

/// `source_reimport`: an imported source read again from its file and merged as Re-import in the
/// Origin panel does: IFC natively, other formats through their reader module; one undo step.
pub fn source_reimport(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let all = c.ed.model.sources().map_err(|e| e.to_string())?;
    let info = match a["source"].as_str() {
        Some(s) => all.iter().find(|i| i.source == s),
        None => all.first(),
    };
    let Some(info) = info else {
        let known: Vec<&str> = all.iter().map(|i| i.source.as_str()).collect();
        return Err(CmdError::wire(
            ErrorCode::NotFound,
            if known.is_empty() { "no imported source in this project".to_string() } else { format!("no such source; the sources are {}", known.join(", ")) },
        ));
    };
    let path = match a["path"].as_str() {
        Some(p) => super::tools_write::local_file_arg(p, c.project_file().as_deref())?,
        None => std::path::PathBuf::from(&info.path),
    };
    if !crate::source_watch::is_ifc(&path) && !has_reader(&path) {
        let ext = path.extension().map_or_else(String::new, |e| e.to_string_lossy().to_ascii_lowercase());
        return Err(format!(
            "no installed reader module reads .{}; IFC needs none. Install the module under Import, then ask again",
            fmt::text(&ext)
        ));
    }
    if !path.is_file() {
        return Err(CmdError::wire(ErrorCode::NotFound, format!("{} does not exist", fmt::text(&path.to_string_lossy()))));
    }
    // the re-import itself never deletes and never lifts the mass-change refusal: the model
    // cannot grant itself either, so what left the file goes through the card like any deletion
    // without a window nobody reads the file: nothing may be queued for it
    if c.windowless {
        return Err("source_reimport needs the application window; this run has none, so nothing is re-imported or deleted".into());
    }
    let flag = |k: &str| a[k].as_bool().unwrap_or(false);
    let (delete, mass) = (flag("delete_removed"), flag("allow_mass_change"));
    let ifc = crate::source_watch::is_ifc(&path);
    let imported: i64 = c.ed.model.sql().query_row("SELECT count(*) FROM ext_ref", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let gone = if ifc && imported > 0 && (delete || mass) { Some(gone_from(c, &path)?) } else { None };
    let mut card = None;
    // only the chat's own card waits for the re-import; another actor deletes by its own call
    let mine = cx.actor == "chat";
    let mut left = vec![];
    if let Some(mut g) = gone.filter(|g| delete && !g.elements.is_empty()) {
        if mine {
            let file = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let title = ddc_ui::Catalog::new(ddc_ui::Lang::from_code(c.lang)).tf(
                "ai.reimport.delete_title",
                &[("file", &fmt::text(&file)), ("n", &g.elements.len().to_string()), ("edited", &g.kept_edited.to_string())],
            );
            let refs: Vec<String> = g.elements.iter().map(|(k, id)| format!("{k}:{id}")).collect();
            let call = json!({"title": title, "why": a["why"], "target": {"refs": refs}});
            let done = super::tools_write::delete_elements(c, &call, cx)?;
            card = Some(serde_json::from_str::<J>(&done.reply.text).unwrap_or(J::String(done.reply.text)));
        } else {
            left = std::mem::take(&mut g.elements);
        }
    }
    let item = card.as_ref().and_then(|c| c["item"].as_u64()).and_then(|i| u32::try_from(i).ok());
    let offer = crate::source_watch::ReimportOffer { path: path.clone(), source: info.source.clone(), item };
    c.audit_as(cx.actor, "tool_write", Some(format!("reimport {}", fmt::text(&info.source))), None, "ok");
    c.send(FromWorker::Reimport(offer));
    let mut o = Out::new(c.max_chars);
    o.put("source", &json!(fmt::text(&info.source)));
    o.put("path", &json!(fmt::text(&path.to_string_lossy())));
    o.put("status", &json!("started"));
    o.put("next", &json!("The Origin panel reads the file and merges it as one undo step; its status line reports updated, kept and conflicts."));
    if let Some(card) = card {
        o.put("deletion", &card);
        o.put("deletion_note", &json!("The re-import itself deletes nothing. What the file no longer has is an item on the card, removed under the same confirmation as any deletion of yours and only once the re-import has landed; if it does not land the item leaves the card. Say how many and from which file, not that they are gone."));
    } else if !left.is_empty() {
        let refs: Vec<String> = left.iter().map(|(k, id)| format!("{k}:{id}")).collect();
        o.put("no_longer_in_file", &json!({"count": refs.len(), "elements": refs.iter().take(200).collect::<Vec<_>>()}));
        o.put("deletion_note", &json!("Nothing is deleted by this call: once the re-import has landed, delete them with delete_elements if the person wants that."));
    } else if delete && !ifc {
        o.put("deletion_note", &json!("Nothing is deleted: for this format only the person can remove what the file no longer has, in the Origin panel."));
    }
    if mass {
        o.put("allow_mass_change_note", &json!("Ignored: only the person can allow a mass change, in the Origin panel."));
    }
    Ok(o.finish().into())
}

/// What a re-import of the IFC at `path` would delete; the project is left as it is.
fn gone_from(c: &mut Core, path: &std::path::Path) -> Result<ddc_io::ifc::Gone, String> {
    let plan = ddc_io::ifc::plan_file(path, &crate::jobs::Progress::new()).map_err(|e| e.to_string())?;
    ddc_io::ifc::gone_by(&mut c.ed.model, &plan).map_err(|e| {
        let e = e.to_string();
        if e.contains(ddc_model::source::MASS_CHANGE) {
            format!(
                "{e}. Only the person can allow this: in the Origin panel, Re-import with large changes allowed; \
                 allow_mass_change has no effect here"
            )
        } else {
            e
        }
    })
}

/// True when an installed, trusted reader module reads the file's format.
fn has_reader(path: &std::path::Path) -> bool {
    let b = crate::import::Bridges::load();
    let entries = crate::import::entries(&b.list);
    crate::import::entry_for(&entries, path).is_some_and(|e| e.dir.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_and_picks_are_read_strictly() {
        assert_eq!(element_arg("wall:12"), Some(("wall".into(), 12)));
        assert_eq!(element_arg("wall12"), None);
        assert_eq!(element_arg("wall:x"), None);
        assert_eq!(pick_arg(&json!("theirs"), "pick"), Ok(Pick::Theirs));
        assert!(pick_arg(&json!("both"), "pick").is_err());
    }
}
