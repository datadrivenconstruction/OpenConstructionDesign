// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A message about a failure names its cause or the next step.

use std::collections::BTreeMap;

const FAILURE: [&str; 12] = [
    "failed", "fails", "could not", "couldn't", "cannot", "can't", "can not", "was not", "were not",
    "unable", "not possible", "not supported",
];
const TELLS: [&str; 19] = [
    "{e}", "{err}", "{error}", "{why}", "{reason}", "{detail}", "{cause}", "{list}", "{path}",
    "{url}", "{}", ": ", "; ", " - ", " — ", "because", "while", "until", "without",
];

/// Labels, titles and questions that are no message of their own.
const EXCEPTIONS: [(&str, &str); 67] = [
    ("ai.audit.status.failed", "a state in a table row, the cause stands beside it"),
    ("ai.step.failed", "a count in the step summary"),
    ("ai.step.state.failed", "a state label, the cause stands under it"),
    ("calc.modal.sturm_fail", "a value in a results table"),
    ("job.failed", "a state label, the cause stands beside it"),
    ("job.state.failed", "a state label, the cause stands beside it"),
    ("links.err.op", "a state in a row"),
    ("mcp.check.mark.failed", "a mark in a check list"),
    ("mesh_tools.failed", "a state label"),
    ("rebar.failed", "a state label"),
    ("save.warn.open_folder", "the path is appended in code"),
    ("update_check.open_failed", "the address is appended in code"),
    ("web_keep.damaged", "a window title, the body says why"),
    ("web_keep.sure", "a question before deleting, not a failure"),
    ("gen.pin.failed", "the cause follows it: appended or shown under it in code"),
    ("links.clash.failed", "the cause follows it: appended or shown under it in code"),
    ("outline_cleanup.failed", "the cause follows it: appended or shown under it in code"),
    ("site_ctx.err", "the cause follows it: appended or shown under it in code"),
    ("xlw.reload_failed", "the cause follows it: appended or shown under it in code"),
    ("xlw.workbook_import_failed", "the cause follows it: appended or shown under it in code"),
    ("boundary_link.failed", "the cause follows it: appended or shown under it in code"),
    ("roof_edge.failed", "the cause follows it: appended or shown under it in code"),
    ("gen.failed", "the cause follows it: appended or shown under it in code"),
    ("ai.err.auth", "the next step is the text shown under it"),
    ("ai.err.blocked", "the next step is the text shown under it"),
    ("ai.err.model", "the next step is the text shown under it"),
    ("ai.err.network", "the next step is the text shown under it"),
    ("ai.err.no_tools", "the next step is the text shown under it"),
    ("ai.err.protocol", "the next step is the text shown under it"),
    ("fam.val.rule_unmeasured", "the next step is the text shown under it"),
    ("gfx.fatal.title", "the next step is the text shown under it"),
    ("update_check.unknown.title", "the next step is the text shown under it"),
    ("update_check.up.error.title", "the next step is the text shown under it"),
    ("refusal.internal.what", "the next step is the text shown under it"),
    ("refusal.snapshot_unavailable.what", "the next step is the text shown under it"),
    ("ai.step.why.invalid", "a reason or a fragment put into another message"),
    ("ai.step.why.network", "a reason or a fragment put into another message"),
    ("ai.step.why.no_tools", "a reason or a fragment put into another message"),
    ("ai.step.why.not_found", "a reason or a fragment put into another message"),
    ("dlg.dw.store.why_read", "a reason or a fragment put into another message"),
    ("dlg.dw.store.why_write", "a reason or a fragment put into another message"),
    ("pe.msg_what_add", "a reason or a fragment put into another message"),
    ("pe.msg_what_compare", "a reason or a fragment put into another message"),
    ("ops.reason.geometry", "a reason or a fragment put into another message"),
    ("ops.reason.unsupported", "a reason or a fragment put into another message"),
    ("edit3d.del.nothing", "a reason or a fragment put into another message"),
    ("rebar.issue.host_shape", "a reason or a fragment put into another message"),
    ("ai.stopped.rest", "a reason or a fragment put into another message"),
    ("sched_ops.wall_length", "a reason or a fragment put into another message"),
    ("boundary_link.blocked", "a state of a link in a list"),
    ("core_tools.ramp.broken_mark", "a mark on the plan"),
    ("gfx.fatal.no_log", "stands in place of a path"),
    ("schv.unreadable", "an entry in a list, says what was done"),
    ("gap_rule.unmeasured", "a value in a table row"),
    ("ai.check.gap_unmeasured", "a value in a table row"),
    ("gen.conflict.title", "a title, what follows is listed under it"),
    ("xlsx_issues.unreadable_title", "a title, what follows is listed under it"),
    ("v3d.caps.unfilled_tip", "the tooltip of an action, not a failure"),
    ("open_summary.mesh_hint", "says what can be done"),
    ("draw_quality.lib.err.family", "states the rule the value has to meet"),
    ("dwg_edit.st.layer_bad", "states the rule the value has to meet"),
    ("xlw.new_rows_not_in_book", "says to export again"),
    ("quick.sets.left", "says what was done with them"),
    ("deliver.err.folder", "the cause follows it: appended or shown under it in code"),
    ("e3d.err", "the cause follows it: appended or shown under it in code"),
    ("sheets.print.build_failed", "the cause follows it: appended or shown under it in code"),
    ("xlw.applied_not_refreshed", "the cause follows it: appended or shown under it in code"),
];

/// Not repaired yet. The list only shrinks: a repaired key leaves it, a new one does not join.
const PENDING: [&str; 3] = [
    "requant.old.steel_kept",
    "xlsx_verify.not_deleted",
    "xlsx_verify.not_written",
];

fn english() -> BTreeMap<String, String> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/data/i18n/en");
    let mut all = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let map: BTreeMap<String, serde_json::Value> = serde_json::from_str(&text).unwrap();
        all.extend(map.into_iter().filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_string()))));
    }
    all
}

/// A second sentence, a placeholder or a joining word carries the cause or the step.
fn bare_failure(text: &str) -> bool {
    let low = text.to_lowercase();
    let second = low.match_indices(". ").any(|(i, _)| low[i + 2..].starts_with(|c: char| !c.is_whitespace()));
    FAILURE.iter().any(|w| low.contains(w)) && !TELLS.iter().any(|m| low.contains(m)) && !second
}

#[test]
fn a_failure_message_names_its_cause_or_the_next_step() {
    let all = english();
    let bare: Vec<&str> = all.iter().filter(|(_, v)| bare_failure(v)).map(|(k, _)| k.as_str()).collect();
    let excused = |k: &str| PENDING.contains(&k) || EXCEPTIONS.iter().any(|e| e.0 == k);
    let new: Vec<&&str> = bare.iter().filter(|k| !excused(k)).collect();
    assert!(new.is_empty(), "say why or what to do next: {new:?}");
    let done: Vec<&&str> = PENDING.iter().filter(|k| !bare.contains(k)).collect();
    assert!(done.is_empty(), "repaired, take out of PENDING: {done:?}");
}

/// Refusals without a failure word that still have to name the step.
const NAMED: [&str; 4] = [
    "quick.clip.nothing",
    "quick.repeat.none",
    "issues.issue.elems_gone",
    "versions.not_found",
];

#[test]
fn a_refusal_without_a_failure_word_names_the_step_too() {
    let all = english();
    for k in NAMED {
        assert!(all[k].contains(". "), "{k}: {}", all[k]);
    }
}
