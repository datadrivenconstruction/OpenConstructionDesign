// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A source scan for writes to the model outside an undo step. A write through `ed.model` that no
//! step owns is either not undoable or, when journaled, shifts every later undo by one entry: run
//! it through `run_op` / `apply_ext`, or list it below with the reason it needs no step.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// `file function` of the writes that are right as they are.
const ALLOWED: &[&str] = &[
    // the units of a new project: stored, and no edit
    "project.rs start_units",
    // the steel weights as this version counts them for an older file: not journaled, and no edit
    "editor/weigh_bg.rs weigh_step",
    // the assistant's scratch copy; the person's Save is the undo step
    "ai/tools_write.rs define_rule",
    "ai/tools_write.rs load_requirements",
    // the step's own command: written here, pushed or replayed by the editor
    "editor.rs apply_add",
    "editor.rs apply_add_opening",
    "editor.rs redo_step",
    "editor.rs set_opening_type",
    "editor.rs undo",
    "editor/cw.rs apply_add_curtains",
    "editor/cw.rs cw_redo",
    "editor/cw.rs edit_room",
    "editor/hist.rs set_project_units",
    "editor/levels.rs delete_level",
    "editor/levels.rs edit_level_with",
    "editor/levels.rs ensure_level",
    "editor/levels.rs level_redo",
    "editor/levels.rs try_add_level",
    "editor/sec.rs add_compass",
    "editor/sec.rs add_view_said",
    "editor/sec.rs delete_view",
    "editor/sec.rs edit_view",
    "editor/sec.rs sec_redo",
    // inside a step run by the caller
    "shell/xlsx_links.rs record",
    "shell/xlsx_links.rs sweep",
    "snap_pin.rs pin_snap",
    "view_gfx_ui/mat_mesh_ui.rs section",
    // settings, logs, ids and file bookkeeping: not content of the project
    "ai/eval/run.rs run_case",
    "ai/mcp_bridge.rs set_policy",
    "ai/session.rs on_applied",
    "ai/ui/family_link.rs allow",
    "ai/ui/mod.rs run",
    "ai/ui/mod.rs save_chat",
    "ai/ui/mod.rs watch_project",
    "links_ui.rs sync",
    "gfx_ui.rs sync_style",
    "params_ui.rs export_shared",
    "phase_ui.rs apply",
    "save/mod.rs record",
    "source_watch.rs strip",
    // a family draft has the family editor's own undo
    "family_editor/mod.rs save_draft",
    // a model being built, opened or rendered, with no history yet or thrown away
    "interact/script.rs run_in",
    "link/foundation.rs build",
    "link/parts.rs parts",
    "logo_ui.rs apply_default",
    "main.rs draw_facade",
    "main.rs draw_levels",
    "main.rs draw_phases",
    "main.rs draw_section_scene",
    "open/build.rs from_cache",
    "open/build.rs tidy",
    "shell/replace_type.rs two_levels",
    "view3d/picture.rs painted",
    // only the screenshot run places the documents on sheets
    "doc_export.rs place_on_sheets",
    // only the screenshot run and a test pin an element for the picture of the question
    "shell/replace_type.rs pin_first",
];

/// Files and functions that only build screenshot and test scenes.
const SCENE_FILES: &[&str] = &[
    "test", "fuzz", "shot", "contract", "demo", "matrix", "_accept", "scoped_", "budget", "sweep",
    "lifecycle", "fixture", "bench", "qa_",
];
/// Product code whose name only looks like a scene: checked like any other.
const NOT_SCENE: &[&str] = &["ai/session/lifecycle.rs", "ai/shot_tool.rs", "ai/snapshot.rs", "ai/ui/budget.rs"];
const SCENE_FNS: &[&str] = &["demo", "layout", "test", "spawn"];

/// The code of a file: no comment lines, nothing from its test module on.
fn code(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    let mut out = String::new();
    let mut test_attr = false;
    for line in text.lines() {
        if line == "#[cfg(test)]" {
            test_attr = true;
        } else if test_attr && !line.starts_with("#[") {
            if line.ends_with('{') && (line.starts_with("mod ") || line.starts_with("pub") && line.contains(" mod ")) {
                break;
            }
            test_attr = false;
        }
        if !line.trim_start().starts_with("//") {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The name after `fn ` when the line declares a function.
fn declared(line: &str) -> Option<&str> {
    let mut l = line.trim_start();
    if let Some(rest) = l.strip_prefix("pub") {
        l = rest.split_once(' ')?.1;
    }
    for q in ["const ", "async ", "unsafe "] {
        l = l.strip_prefix(q).unwrap_or(l);
    }
    l.strip_prefix("fn ")?.split(['(', '<']).next()
}

/// (name, text up to the next function).
fn functions(code: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for line in code.lines() {
        if let Some(name) = declared(line) {
            out.push((name.to_string(), String::new()));
        }
        if let Some((_, body)) = out.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

fn sources(dir: PathBuf) -> Vec<(String, PathBuf)> {
    let (mut out, mut dirs) = (vec![], vec![dir.clone()]);
    while let Some(d) = dirs.pop() {
        for f in std::fs::read_dir(d).unwrap() {
            let path = f.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let name = path.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/");
                out.push((name, path));
            }
        }
    }
    out
}

fn ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Methods called on `receiver` (a whole word): `receiver.name(`, also over a line break.
fn calls<'a>(text: &'a str, receiver: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    text.match_indices(receiver).filter_map(move |(i, _)| {
        if text[..i].chars().next_back().is_some_and(ident) {
            return None;
        }
        let rest = text[i + receiver.len()..].trim_start().strip_prefix('.')?.trim_start();
        let name = &rest[..rest.find(|c| !ident(c))?];
        rest[name.len()..].starts_with('(').then_some(name)
    })
}

/// `Model` methods that write: themselves or through another of its methods.
fn writers() -> BTreeSet<String> {
    const WRITES: &[&str] = &[
        ".op(", ".atomic(", "INSERT ", "UPDATE ", "DELETE FROM", "set_ai_policy(", "policy_op(",
    ];
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../model/src");
    let mut fns = vec![];
    for (name, path) in sources(model) {
        if name.ends_with("tests.rs") || name.contains("tests/") {
            continue;
        }
        for (f, body) in functions(&code(&path)) {
            let head = body.split('{').next().unwrap_or_default();
            if body.trim_start().starts_with("pub fn") && (head.contains("&self") || head.contains("&mut self")) {
                fns.push((f, body));
            }
        }
    }
    let mut out: BTreeSet<String> =
        fns.iter().filter(|(_, b)| WRITES.iter().any(|w| b.contains(w))).map(|(f, _)| f.clone()).collect();
    for _ in 0..4 {
        let more: Vec<String> = fns
            .iter()
            .filter(|(_, b)| calls(b, "self").any(|c| out.contains(c)))
            .map(|(f, _)| f.clone())
            .collect();
        out.extend(more);
    }
    out
}

#[test]
fn no_write_to_the_model_outside_an_undo_step() {
    let writers = writers();
    assert!(writers.len() > 300, "the scan found {} writing methods", writers.len());
    let mut bad = vec![];
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for (file, path) in sources(app) {
        if !NOT_SCENE.contains(&file.as_str()) && SCENE_FILES.iter().any(|s| file.contains(s)) {
            continue;
        }
        for (f, body) in functions(&code(&path)) {
            if SCENE_FNS.iter().any(|s| f.contains(s)) {
                continue;
            }
            let mut found: Vec<&str> = calls(&body, "model").collect();
            // `let m = &mut ed.model;` writes through `m`
            for line in body.lines() {
                let Some((name, value)) = line.trim().strip_prefix("let ").and_then(|l| l.split_once(" = &mut ")) else {
                    continue;
                };
                if value.ends_with("ed.model;") {
                    found.extend(calls(&body, name));
                }
            }
            let at = format!("{file} {f}");
            found.retain(|m| writers.contains(*m));
            if !found.is_empty() && !ALLOWED.contains(&at.as_str()) {
                bad.push(format!("{at}: {found:?}"));
            }
        }
    }
    bad.sort();
    assert!(bad.is_empty(), "writes outside an undo step:\n{}", bad.join("\n"));
}
