// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Meta test: the assistant changes the model only through the executor layer.
//!
//! Every non-test source of the AI crates (`crates/ai/src`, `crates/app/src/ai`) is scanned for
//! the calls that write the live model or its undo stack: `run_op`, `OpFn(`, `op_done`,
//! `apply_ext`/`apply_xlsx`/`apply_import`, `replace_model`, `rollback_to`, `undo()`/`redo()`,
//! direct SQL, and the `model.<mutator>(` calls. A file that holds one is either the executor
//! layer or listed in `ALLOWED` with the reason its writes never reach the live model. A button of
//! a panel writes through `exec::apply_one(.., ModelStep::Direct(..))`, never by itself.
//! The list may only shrink.

use std::path::{Path, PathBuf};

/// (path from `crates/`, why its writes are not a bypass).
const ALLOWED: &[(&str, &str)] = &[
    ("app/src/ai/exec.rs", "the executor: the one undo-step write to the live model"),
    ("app/src/ai/history.rs", "the undo_step and redo_step tools, and the panels' buttons for them"),
    ("app/src/ai/run_end.rs", "take_back: the headless undo of the assistant's own last step"),
    ("app/src/ai/session.rs", "the scratch copy of a session; the live model is never replaced"),
    ("app/src/ai/session/mcp_ops.rs", "a dry run on a scratch copy"),
    ("app/src/ai/options_gen.rs", "a candidate built on a scratch copy"),
    ("app/src/ai/plan.rs", "compile on the scratch copy: rolls its probe steps back"),
    ("app/src/ai/ui/point_marks.rs", "a preview on a scratch copy"),
    ("app/src/ai/tools_write.rs", "tool handlers: they write the scratch model a plan is drafted on"),
];

const SINKS: &[&str] = &[
    ".run_op(", "OpFn(", ".op_done(", ".apply_ext(", ".apply_xlsx", ".apply_import", ".replace_model(",
    ".commit_walls(", ".edit_wall(", ".set_opening_", ".undo()", ".redo()", ".rollback_to(",
    ".save_rule(", ".save_requirements(", ".sql().execute", "execute_batch(", ".atomic(",
];

/// `model.<prefix>…(`: a write on a model, not a read.
const MUTATORS: &[&str] = &["add_", "delete_", "update_", "load_", "promote_", "revert_op(", "remove_", "insert_", "set_param", "set_opening", "set_instances"];

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if name != "tests" && name != "eval" {
                files(&p, out);
            }
        } else if name.ends_with(".rs") && !name.starts_with("tests_") && !name.ends_with("tests.rs") && !name.ends_with("_test.rs") {
            out.push(p);
        }
    }
}

/// The lines before the file's inline `#[cfg(test)] mod x {`.
fn prod_lines(text: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut end = lines.len();
    for i in 0..lines.len().saturating_sub(1) {
        let next = lines[i + 1].trim_start();
        let next = next.strip_prefix("pub(crate) ").or_else(|| next.strip_prefix("pub ")).unwrap_or(next);
        if lines[i].trim() == "#[cfg(test)]" && next.starts_with("mod ") && next.trim_end().ends_with('{') {
            end = i;
            break;
        }
    }
    lines[..end].iter().enumerate().map(|(i, l)| (i + 1, *l)).collect()
}

fn writes(line: &str) -> Option<String> {
    let t = line.trim_start();
    if t.starts_with("//") {
        return None;
    }
    if let Some(s) = SINKS.iter().find(|s| line.contains(**s)) {
        return Some(s.to_string());
    }
    let at = line.find(".model.").or_else(|| line.find("model."))?;
    let rest = &line[at..];
    let rest = rest.trim_start_matches(".model.").trim_start_matches("model.");
    MUTATORS.iter().find(|m| rest.starts_with(**m)).map(|m| format!("model.{m}*"))
}

#[test]
fn only_the_executor_layer_writes_the_model() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut all = vec![];
    files(&root.join("ai/src"), &mut all);
    files(&root.join("app/src/ai"), &mut all);
    assert!(all.len() > 50, "the scan found {} files: wrong root", all.len());
    let mut offenders = vec![];
    let mut used = std::collections::BTreeSet::new();
    for f in &all {
        let rel = f.strip_prefix(&root).unwrap().to_string_lossy().replace('\', "/");
        let rel = rel.trim_start_matches("./").to_string();
        let allowed = ALLOWED.iter().any(|(p, _)| *p == rel);
        let text = std::fs::read_to_string(f).unwrap();
        for (n, l) in prod_lines(&text) {
            if let Some(w) = writes(l) {
                if allowed {
                    used.insert(rel.clone());
                } else {
                    offenders.push(format!("{rel}:{n}: {w}: {}", l.trim()));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "AI-side code writes the model outside the executor layer; route it through \
         exec::apply_one(ed, ModelStep::Direct(..)) or a registered tool:\n{}",
        offenders.join("\n")
    );
    let idle: Vec<_> = ALLOWED.iter().filter(|(p, _)| !used.contains(*p)).map(|(p, _)| *p).collect();
    assert!(idle.is_empty(), "ALLOWED lists files with no write any more, delete them: {idle:?}");
}
