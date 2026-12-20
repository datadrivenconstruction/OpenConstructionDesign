// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Offline bench of the MCP tool lists: listing tokens per profile and how many tasks reach
//! their tool with the list alone or one find_tools call. No model, no network.
//! `ddc-mcp-bench [--ledger FILE]` prints one JSON line per profile and appends them to FILE.

use ddc_ai::mcp::tools::{self, Profile};
use serde_json::{json, Value as J};
use std::io::Write;

const TASKS: &str = include_str!("../../data/evals/mcp/tasks.json");
/// Hits of one find_tools reply an agent reads before it picks.
const TOP: usize = 5;

/// Tokens of a JSON text, estimated as four bytes per token.
fn tokens(v: &J) -> usize {
    v.to_string().len().div_ceil(4)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ledger = args.iter().position(|a| a == "--ledger").and_then(|i| args.get(i + 1));
    let tasks: Vec<J> = serde_json::from_str(TASKS).expect("tasks.json is a JSON list");
    let rev = std::env::var("GITHUB_SHA").unwrap_or_default().chars().take(9).collect::<String>();
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut lines = vec![];
    for (label, p) in [("full", Profile::Full), ("compact", Profile::Compact), ("core", Profile::Core)] {
        let list = p.list();
        let names: Vec<&str> = list.as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        let list_tokens = tokens(list);
        let (mut listed, mut found, mut extra) = (0, 0, 0);
        let mut missed = vec![];
        for t in &tasks {
            let want = t["tool"].as_str().unwrap();
            if names.contains(&want) {
                listed += 1;
                continue;
            }
            let reply = tools::find_tools(t["task"].as_str().unwrap());
            let hit = reply["tools"].as_array().is_some_and(|h| h.iter().take(TOP).any(|x| x["name"] == want));
            if hit {
                found += 1;
                extra += tokens(&reply) + tokens(&tools::find_tools(want));
            } else {
                missed.push(want);
            }
        }
        let n = tasks.len();
        let reached = listed + found;
        let line = json!({"at": at, "rev": rev, "profile": label, "tools": names.len(), "list_tokens": list_tokens,
            "tasks": n, "listed": listed, "found_top5": found, "reached": format!("{reached}/{n}"),
            "tokens_per_task": list_tokens + extra / n.max(1), "missed": missed});
        println!("{line}");
        lines.push(line.to_string());
    }
    if let Some(path) = ledger {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).expect("ledger opens");
        for l in lines {
            writeln!(f, "{l}").expect("ledger writes");
        }
    }
}
