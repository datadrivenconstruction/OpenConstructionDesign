// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A hint that names a tool call names one that passes: its arguments are those of the tool.

use super::rows_call;
use crate::ai::pose::{parse_pose, Facts};
use crate::ai::session::pure_exec::PureRun;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

type Args = BTreeMap<&'static str, BTreeSet<String>>;

/// The arguments of every tool, from the schema a call is checked against.
fn known() -> Args {
    let args = |s: &ddc_ai::catalog::ToolSpec| -> BTreeSet<String> {
        let shown = (s.input)().to_json();
        shown["properties"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
    };
    ddc_ai::catalog::catalog().iter().map(|s| (s.name, args(s))).collect()
}

/// Argument names that are also words of a sentence after a tool's name.
const PROSE: [&str; 7] = ["a", "after", "at", "first", "names", "on", "to"];
/// The same for one tool: "a ready set_rule patch", "edit_type changes the floor type".
const SAID: [(&str, &str); 11] = [
    ("compare_variants", "variant"),
    ("create_elements", "kind"),
    ("create_geometry", "parts"),
    ("edit_type", "changes"),
    ("generate_project", "each"),
    ("generate_project", "typology"),
    ("place_fixtures", "z"),
    ("render_sheet", "each"),
    ("rerun_recipe", "changes"),
    ("set_rule", "changes"),
    ("set_rule", "patch"),
];

/// Every place of `line` that names a tool, and what follows the name.
fn named<'a>(line: &'a str, tools: &Args) -> Vec<(&'static str, &'a str)> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = vec![];
    for t in tools.keys().copied().filter(|t| t.contains('_')) {
        for (at, _) in line.match_indices(t) {
            let before = line[..at].chars().next_back();
            if before.is_some_and(|c| word(c) || matches!(c, '.' | ':')) {
                continue;
            }
            let after = &line[at + t.len()..];
            if let Some(rest) = after.strip_prefix('`').unwrap_or(after).strip_prefix(' ') {
                out.push((t, rest.strip_prefix("with ").unwrap_or(rest)));
            }
        }
    }
    out
}

/// The keys of the object `s` starts with, written as JSON or as {a, b}; none for a placeholder.
fn keys(s: &str) -> Vec<String> {
    let (mut depth, mut top, mut quoted) = (0, String::new(), false);
    for c in s.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        match c {
            '{' | '[' | '(' if !quoted => depth += 1,
            '}' | ']' | ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            ',' if quoted => {}
            _ if depth == 1 => top.push(c),
            _ => {}
        }
    }
    if !top.contains([',', '"']) {
        return vec![];
    }
    let key = |p: &str| p.split(':').next().unwrap_or_default().trim().trim_matches('"').to_string();
    let plain = |k: &String| !k.is_empty() && k.chars().all(|c| c.is_ascii_lowercase() || c == '_');
    top.split(',').map(key).filter(plain).collect()
}

/// The arguments `line` of a source file gives a tool that has none of that name.
fn wrong(line: &str, tools: &Args) -> Vec<String> {
    let line = line.replace("\\\"", "\"").replace("{{", "{").replace("}}", "}");
    let mut out = vec![];
    for (tool, rest) in named(&line, tools) {
        let said: Vec<String> = if rest.starts_with('{') {
            keys(rest)
        } else {
            let w: String = rest.chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').collect();
            let arg = w == "category" || tools.values().any(|a| a.contains(&w));
            let prose = PROSE.contains(&w.as_str()) || SAID.contains(&(tool, w.as_str()));
            if arg && !prose {
                vec![w]
            } else {
                vec![]
            }
        };
        out.extend(said.into_iter().filter(|k| !tools[tool].contains(k)).map(|k| format!("{tool} has no {k}")));
    }
    out
}

/// The lines of a source file without comments, a string continued with `\` as one line, each with
/// the number it starts at.
fn lines(text: &str) -> Vec<(usize, String)> {
    let (mut out, mut open) = (vec![], None::<(usize, String)>);
    for (i, l) in text.lines().enumerate() {
        let (at, said) = match open.take() {
            Some((at, said)) => (at, said + l.trim_start()),
            None if l.trim_start().starts_with("//") => continue,
            None => (i + 1, l.to_string()),
        };
        match said.strip_suffix('\\') {
            Some(s) => open = Some((at, s.to_string())),
            None => out.push((at, said)),
        }
    }
    out.extend(open);
    out
}

fn scan(dir: &Path, tools: &Args, bad: &mut Vec<String>, files: &mut usize) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            scan(&p, tools, bad, files);
        } else if name.ends_with(".rs") && !name.contains("test") {
            *files += 1;
            let text = std::fs::read_to_string(&p).unwrap();
            for (at, l) in lines(&text) {
                bad.extend(wrong(&l, tools).into_iter().map(|w| format!("{name}:{at}: {w}")));
            }
        }
    }
}

#[test]
fn every_tool_call_named_in_a_text_has_arguments_the_tool_takes() {
    let tools = known();
    for l in [
        "take references from query_elements cat wall",
        "query_elements with cat wall lists them",
        "query_elements category mep lists them",
        r#"send query_elements {{\"cat\": \"wall\"}}"#,
        "edit_level {level, name, height}",
        "send `query_elements cat wall`",
        "send `query_elements` with cat wall",
    ] {
        assert_eq!(wrong(l, &tools).len(), 1, "{l}: {:?}", wrong(l, &tools));
    }
    for l in ["query_elements finds them", "query_elements {}", "edit_level {level, name, elevation}", "set_material {a}"] {
        assert!(wrong(l, &tools).is_empty(), "{l}: {:?}", wrong(l, &tools));
    }
    let split = lines("// query_elements cat wall\n\"take query_elements \\\n    cat wall\"\nend");
    assert_eq!(split, [(2, "\"take query_elements cat wall\"".to_string()), (4, "end".to_string())]);
    assert_eq!(wrong(&split[0].1, &tools).len(), 1);
    let app = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (mut bad, mut files) = (vec![], 0);
    scan(&app.join("src").join("ai"), &tools, &mut bad, &mut files);
    scan(&app.join("..").join("ai").join("src"), &tools, &mut bad, &mut files);
    assert!(files > 100, "{files} files read");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The calls written out in a text: a tool's name and the JSON after it.
fn calls(text: &str) -> Vec<(&'static str, J)> {
    let json = |s: &str| -> Option<J> { serde_json::Deserializer::from_str(s).into_iter::<J>().next()?.ok() };
    let all = named(text, &known());
    all.into_iter().filter(|c| c.1.starts_with('{')).filter_map(|(t, s)| Some((t, json(s)?))).collect()
}

/// Every text in an answer.
fn texts(v: &J, out: &mut Vec<String>) {
    match v {
        J::String(s) => out.push(s.clone()),
        J::Array(a) => a.iter().for_each(|x| texts(x, out)),
        J::Object(o) => o.values().for_each(|x| texts(x, out)),
        _ => {}
    }
}

/// Sends every call `text` names; at least one is named.
fn send(r: &mut PureRun, text: &str) {
    let all = calls(text);
    assert!(!all.is_empty(), "no call in: {text}");
    for (tool, args) in all {
        let spec = ddc_ai::catalog::find(tool).unwrap();
        assert_eq!(ddc_ai::catalog::validate(spec, &args), Ok(()), "{tool} {args}");
        let o = r.call(tool, &args);
        assert!(!o.is_error, "{tool} {args}: {}", o.text);
    }
}

#[test]
fn the_call_a_refusal_names_passes_when_it_is_sent() {
    let ed = crate::editor::Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "hint-calls");
    let wall = json!({"title": "t", "cat": "wall", "items": [{"a": [0, 0], "b": [6, 0]}]});
    let o = r.call("create_elements", &wall);
    assert!(!o.is_error, "{}", o.text);
    for (tool, args) in [
        ("delete_elements", json!({"title": "t", "target": {"refs": ["wall:987"]}})),
        ("place_foundation", json!({"title": "t", "why": "asked", "kind": "strip", "level": 1, "walls": ["wall:987"]})),
        ("insert_mep_fitting", json!({"title": "t", "why": "asked", "run": "mep:987", "kind": "cap"})),
    ] {
        let o = r.call(tool, &args);
        assert!(o.is_error, "{tool}: {}", o.text);
        let mut said = vec![];
        texts(&serde_json::from_str(&o.text).unwrap(), &mut said);
        send(&mut r, &said.join("\n"));
    }
    let no_room = parse_pose(&json!({"room": "9.99"}), &Facts::default()).unwrap_err();
    send(&mut r, &no_room.fix);
    for cat in [
        "wall", "door", "window", "opening", "curtain", "floor", "room", "column", "beam", "roof", "ceiling", "stair",
        "railing", "mep", "comp", "solid", "freeform", "mass", "imported", "shaft", "grid", "level",
    ] {
        send(&mut r, &rows_call(cat));
    }
}
