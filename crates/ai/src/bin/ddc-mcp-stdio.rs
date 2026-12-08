// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lets an agent that speaks only stdio talk to the running editor.
//! Port: `--port N` or `DDC_MCP_PORT`. Token: `DDC_MCP_TOKEN`, otherwise the OS key store.
//! `--compact`: list only the core tools and find_tools, describe_tool, call_tool.

use ddc_ai::mcp::load_token;
use ddc_ai::mcp::stdio::{run, StdioConfig};
use ddc_ai::secret::default_store;
use ddc_ai::Secret;
use std::io;
use std::process::ExitCode;

fn port_from(args: &[String]) -> Option<u16> {
    let at = args.iter().position(|a| a == "--port");
    let text = match at {
        Some(i) => args.get(i + 1).cloned(),
        None => std::env::var("DDC_MCP_PORT").ok(),
    };
    text?.parse().ok().filter(|p| *p != 0)
}

fn token() -> Result<Secret, String> {
    if let Ok(t) = std::env::var("DDC_MCP_TOKEN") {
        if !t.is_empty() {
            return Ok(Secret::new(t));
        }
    }
    let store = default_store();
    match load_token(store.as_ref()) {
        Ok(Some(t)) => Ok(t),
        Ok(None) => Err(
            "no token: turn the server on in the editor's settings, or set DDC_MCP_TOKEN"
                .to_string(),
        ),
        Err(e) => Err(format!("cannot read the token: {e}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(port) = port_from(&args) else {
        eprintln!("usage: ddc-mcp-stdio --port N [--compact] (the port shown in the editor's settings)");
        return ExitCode::from(2);
    };
    let token = match token() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let compact = args.iter().any(|a| a == "--compact");
    let cfg = StdioConfig { port, token, compact };
    let stdin = io::stdin();
    let stdout = io::stdout();
    match run(&cfg, &mut stdin.lock(), &mut stdout.lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// `?tools=compact`: a short list whose three meta tools reach every other tool; the plain
/// address keeps the full list.
#[test]
fn compact_list_finds_describes_and_calls_every_tool() {
    let (_h, mut c, seen) = start();
    let full = c.request("tools/list", json!({})).unwrap().json();
    assert_eq!(&full["result"]["tools"], tools::list_json());
    c.path = "/mcp?tools=compact".to_string();
    let l = c.request("tools/list", json!({})).unwrap().json();
    let short = l["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = short.iter().map(|t| t["name"].as_str().unwrap()).collect();
    let all = tools::list_json().as_array().unwrap().len();
    assert!(short.len() * 4 < all, "{} of {all} listed", short.len());
    for m in [tools::FIND_TOOLS, tools::DESCRIBE_TOOL, tools::CALL_TOOL] {
        assert!(names.contains(&m), "{m} missing: {names:?}");
    }
    for n in &names {
        assert!(tools::is_meta(n) || tools::find(n).is_some(), "{n} is not a tool");
    }

    let (found, is_error) = c.tool(tools::FIND_TOOLS, json!({"query": "door width"}));
    assert!(!is_error, "{found}");
    let hits = found["tools"].as_array().unwrap();
    assert!(!hits.is_empty() && hits.len() <= crate::limits::MCP_FIND.us(), "{found}");
    assert!(hits.iter().all(|h| tools::find(h["name"].as_str().unwrap()).is_some()), "{found}");
    let (groups, _) = c.tool(tools::FIND_TOOLS, json!({}));
    assert_eq!(groups["groups"].as_array().unwrap().len(), crate::toolset::groups().len());

    let (d, is_error) = c.tool(tools::DESCRIBE_TOOL, json!({"name": "create_elements"}));
    assert!(!is_error, "{d}");
    assert_eq!(Some(&d["tool"]), tools::list_json().as_array().unwrap().iter().find(|t| t["name"] == "create_elements"));
    let (_, is_error) = c.tool(tools::DESCRIBE_TOOL, json!({"name": "no_such_tool"}));
    assert!(is_error);

    let before = seen.load(Ordering::SeqCst);
    let (r, is_error) = c.tool(tools::CALL_TOOL, json!({"name": "get_context", "arguments": {}}));
    assert!(!is_error, "{r}");
    assert_eq!(r["tool"], "get_context", "the editor ran the named tool");
    assert_eq!(seen.load(Ordering::SeqCst), before + 1);
    let (_, is_error) = c.tool(tools::CALL_TOOL, json!({"name": tools::CALL_TOOL}));
    assert!(is_error, "call_tool never calls itself");
    assert_eq!(seen.load(Ordering::SeqCst), before + 1);
}
