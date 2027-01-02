// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

fn args(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// `help <topic>` as the texts write it, up to the first character that ends a topic word.
fn help_topics(text: &str) -> Vec<String> {
    text.match_indices("help ")
        .filter(|(i, _)| !text[..*i].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_'))
        .map(|(i, m)| text[i + m.len()..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>())
        .filter(|t| t.contains('_'))
        .collect()
}

#[test]
fn every_help_topic_a_shown_tool_points_to_answers_on_the_command_line() {
    let mut asked = std::collections::BTreeSet::new();
    for s in tools() {
        let (text, code) = show(s.name, false);
        assert_eq!(code, EXIT_OK, "{}", s.name);
        asked.extend(help_topics(&text));
    }
    assert!(asked.contains("field_notes"), "{asked:?}");
    for topic in asked {
        let (a, json_out, _, _) = parse(&args(&["help", &topic])).unwrap_or_else(|e| panic!("help {topic}: {e}"));
        let (text, code) = run(&a, json_out, false);
        assert_eq!(code, EXIT_OK, "help {topic}: {text}");
        assert!(!text.starts_with("error") && text.len() > 40, "help {topic}: {text}");
    }
    let (a, _, _, _) = parse(&args(&["help"])).unwrap();
    let (text, code) = run(&a, false, false);
    assert!(code == EXIT_OK && text.contains("field_notes"), "{text}");
    let (a, _, _, _) = parse(&args(&["help", "no_such_topic_here"])).unwrap();
    assert_eq!(run(&a, false, false).1, EXIT_FAILED);
}

/// Catalog tools a text names by whole word that the command line does not offer.
fn not_here(text: &str) -> Vec<&'static str> {
    let here: Vec<&str> = tools().iter().map(|s| s.name).collect();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let named = |n: &str| text.match_indices(n).any(|(i, _)| !word(text[..i].chars().next_back()) && !word(text[i + n.len()..].chars().next()));
    catalog::catalog().iter().map(|s| s.name).filter(|n| !here.contains(n) && named(n)).collect()
}

#[test]
fn a_tool_named_in_a_shown_text_is_callable_or_said_to_be_chat_only() {
    let mut noted = 0;
    for s in tools() {
        let (text, _) = show(s.name, false);
        for n in not_here(&text) {
            assert!(text.contains(&format!("Note: {n} ")) && text.contains("chat only"), "{}: names {n} with no note", s.name);
            noted += 1;
        }
    }
    assert!(noted > 0, "render_sheet is named by the drawing tools");
    let (a, _, _, _) = parse(&args(&["show", "render_sheet"])).unwrap();
    let (text, code) = run(&a, false, false);
    assert_eq!(code, EXIT_FAILED);
    assert!(text.contains("--auto-sheets") && !text.contains("the tools are"), "{text}");
}

fn has_word(text: &str, w: &str) -> bool {
    let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
    text.match_indices(w).any(|(i, _)| edge(text[..i].chars().next_back()) && edge(text[i + w.len()..].chars().next()))
}

#[test]
fn every_tool_says_where_it_runs_and_the_list_names_every_tool_the_help_mentions() {
    let (listed, _) = list(false);
    let (json, _) = list(true);
    let rows: Value = serde_json::from_str(&json).unwrap();
    let rows = rows["tools"].as_array().unwrap();
    assert_eq!(rows.len(), catalog::catalog().len(), "the list leaves a tool out");
    for r in rows {
        let w = r["where"].as_str().unwrap();
        assert!(["cli", "window", "chat"].contains(&w), "{}: where is {w}", r["name"]);
    }
    let sheet = rows.iter().find(|r| r["name"] == "render_sheet").expect("render_sheet is not listed");
    assert_eq!(sheet["where"], "window");
    let line = listed.lines().find(|l| l.starts_with("render_sheet")).unwrap();
    assert!(line.contains("window only"), "{line}");
    // a tool named in another tool's help is on the list, marked where it does not run here
    for s in catalog::catalog() {
        for t in catalog::catalog().iter().filter(|t| t.name != s.name && has_word(s.summary, t.name)) {
            assert!(listed.lines().any(|l| l.starts_with(t.name)), "{} names {}, which the list lacks", s.name, t.name);
        }
    }
}

#[test]
fn a_window_only_tool_is_refused_with_its_reason_not_as_unknown() {
    let e = check("render_sheet", &json!({})).unwrap_err();
    // the reason in main's wording, never the list of unknown names
    assert!(e.starts_with("render_sheet: ") && e.contains("chat only") && !e.contains("the tools are"), "{e}");
    let (t, code) = show("render_sheet", false);
    assert_eq!(code, EXIT_FAILED);
    assert!(t.contains("chat only") && t.contains("--auto-sheets") && !t.contains("the tools are"), "{t}");
}

#[test]
fn view_tools_are_marked_window_only_and_refused_with_the_reason() {
    let (json, _) = list(true);
    let rows: Value = serde_json::from_str(&json).unwrap();
    let rows = rows["tools"].as_array().unwrap();
    let (listed, _) = list(false);
    for n in ["show_elements", "isolate_elements", "color_by", "select_similar", "reset_view"] {
        let r = rows.iter().find(|r| r["name"] == n).unwrap_or_else(|| panic!("{n} is not listed"));
        assert_eq!(r["where"], "window", "{n}");
        let line = listed.lines().find(|l| l.starts_with(n)).unwrap();
        assert!(line.contains("window only"), "{line}");
        let e = check(n, &json!({})).unwrap_err();
        assert!(e.starts_with(&format!("{n}: ")) && e.contains("open window") && e.contains("query_elements") && !e.contains("the tools are"), "{e}");
    }
    assert!(tools().iter().all(|s| s.kind != catalog::Kind::View), "a view tool runs in ddc tool");
}

#[test]
fn an_mcp_only_name_is_answered_with_the_command_that_does_it() {
    for (n, way) in [("export_ifc", "--export ifc"), ("export_pdf", "--export pdf"), ("export_xlsx", "--export xlsx"), ("project_info", "ddc info"), ("request_apply", "--out")] {
        let e = check(n, &json!({})).unwrap_err();
        assert!(e.starts_with(&format!("{n}: ")) && e.contains(way) && !e.contains("the tools are"), "{e}");
    }
    for t in ddc_ai::mcp::tools::only_here() {
        let e = check(t.name, &json!({})).unwrap_err();
        assert!(e.contains("MCP connection only"), "{}: {e}", t.name);
    }
}

#[test]
fn a_card_tool_is_marked_chat_only_and_refused() {
    let (json, _) = list(true);
    let rows: Value = serde_json::from_str(&json).unwrap();
    let rows = rows["tools"].as_array().unwrap();
    let of = |n: &str| rows.iter().find(|r| r["name"] == n).unwrap_or_else(|| panic!("{n} is not listed"))["where"].clone();
    for n in ["create_issue", "review_clashes", "define_rule", "load_requirements", "export_ids_report", "ids_to_issues", "merge_copy", "source_reimport", "redo_step", "family_quick"] {
        assert_eq!(of(n), "chat", "{n}");
        let e = check(n, &json!({})).unwrap_err();
        assert!(e.starts_with(&format!("{n}: ")) && e.contains("chat"), "{e}");
    }
    for n in ["attachments_list", "attachments_read", "undo_step", "history_recent"] {
        assert_eq!(of(n), "cli", "{n}");
    }
    for r in rows.iter().filter(|r| r["where"] == "cli") {
        assert!(ddc_ai::mcp::tools::runs_on_command_line(r["name"].as_str().unwrap()), "{r}");
    }
}

/// Without a card these answer "offered" and write nothing, so the command line refuses them.
#[test]
fn a_tool_that_needs_a_card_to_write_is_not_run_on_the_command_line() {
    for (n, way) in [("export_dwg", "--export dwg"), ("export_schedule", "--export xlsx"), ("family_export", "ddc family-export")] {
        assert!(tools().iter().all(|s| s.name != n), "{n}");
        let e = check(n, &json!({})).unwrap_err();
        assert!(e.contains("chat only") && e.contains(way), "{e}");
    }
}

#[test]
fn a_batch_file_is_a_list_of_named_calls_with_object_args() {
    let ok = batch_calls(r#"[{"tool":"query_elements","args":{"filter":"wall"}},{"tool":"model_summary"}]"#).unwrap();
    assert_eq!(ok.len(), 2);
    assert_eq!(ok[1]["args"], json!({}));
    for bad in ["{}", "[]", r#"[{"args":{}}]"#, r#"[{"tool":"x","args":3}]"#, "nope"] {
        assert!(batch_calls(bad).is_err(), "{bad}");
    }
}

#[test]
fn attach_files_are_collected_in_order_and_reach_the_tool() {
    let dir = std::env::temp_dir().join(format!("ddc_tool_attach_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("brief.csv");
    std::fs::write(&f, "a,b\n1,2\n").unwrap();
    let f = f.to_string_lossy().into_owned();
    let (a, json_out, _, _) = parse(&args(&["attachments_list", "--attach", &f, "--attach", &f, "--json"])).unwrap();
    assert_eq!(a.attach.len(), 2);
    assert!(parse(&args(&["attachments_list", "--attach"])).is_err());
    let (a, _, _, _) = parse(&args(&["attachments_list", "--attach", &f])).unwrap();
    let (text, code) = run(&a, json_out, false);
    assert_eq!(code, EXIT_OK, "{text}");
    assert!(text.contains("brief.csv") && text.contains("\"count\":1"), "{text}");
    let (a, _, _, _) = parse(&args(&["attachments_list"])).unwrap();
    let (text, _) = run(&a, false, false);
    assert!(text.contains("\"count\":0"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_run_with_out_that_saved_nothing_says_that_no_file_was_written() {
    let out = std::env::temp_dir().join(format!("ddc_tool_unwritten_{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let path = out.to_string_lossy().into_owned();
    let (mut a, _, _, _) = parse(&args(&["model_summary"])).unwrap();
    a.out = Some(out.clone());
    for json_out in [false, true] {
        let (text, code) = run(&a, json_out, false);
        assert_eq!(code, EXIT_OK, "{text}");
        assert!(text.contains("nothing was written to"), "{path}: {text}");
        assert!(!out.exists());
    }
    a.action = Action::Batch;
    a.args = json!([{"tool": "model_summary", "args": {}}]);
    let (text, _) = run(&a, false, false);
    assert!(text.contains("nothing was written to"), "{text}");
}


#[test]
fn the_version_tools_say_what_a_command_line_does_instead() {
    for n in ["list_versions", "compare_versions", "save_version"] {
        assert!(why_not_here(n).contains("--out"), "{n}: {}", why_not_here(n));
    }
}
